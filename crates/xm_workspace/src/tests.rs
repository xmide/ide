//! Tests that drive a whole workspace window through keys and actions.

use super::*;
use crate::activity_bar::PanelDock;
use gpui::{Focusable, Modifiers, MouseButton, TestAppContext, point};
use xm_actions::Keymap;

/// The sizes of the theme the tests run with.
fn sizes() -> xm_theme::ThemeSizes {
    xm_theme::Theme::dark().sizes
}

/// Sets up actions and keys the way the binary does, and opens a workspace window.
/// A window as it is once something was opened: with a tab that was used, Untitled-1, and
/// the docks.
fn open_workspace(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut gpui::VisualTestContext) {
    let (workspace, cx) = open_new_window(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_untitled_tab(window, cx);
        // Typed in and undone: a file that opens does not take the place of this tab.
        let view = workspace.area.pane.read(cx).active_view().unwrap().clone();
        let document = view
            .downcast::<Editor>()
            .unwrap()
            .read(cx)
            .document()
            .clone();
        document.update(cx, |document, cx| {
            document.replace(&[(0..0, "typed")], cx);
            document.undo(cx);
        });
        workspace.docks().into_iter().for_each(Dock::show);
        workspace.docks_await_folder = false;
    });
    (workspace, cx)
}

/// A window as it starts.
fn open_new_window(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut gpui::VisualTestContext) {
    // The moment given to the local files to answer (`files.rs`) is always enough here:
    // without this it is as long as the dice say, at times too short.
    cx.executor().set_block_on_ticks(1000..=1000);
    cx.update(|cx| {
        xm_theme::init(cx);
        let mut registry = ActionRegistry::new();
        register_actions(&mut registry).unwrap();
        xm_theme::register_actions(&mut registry).unwrap();
        xm_editor::register_actions(&mut registry).unwrap();
        let keymap = Keymap::new()
            .bind("cmd-b", "workspace.toggle_side_dock")
            .bind("f8", "workspace.next_problem")
            .bind("shift-f8", "workspace.previous_problem")
            .bind("cmd-alt-b", "workspace.toggle_secondary_side_dock")
            .bind("cmd-j", "workspace.toggle_bottom_dock")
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
            .bind("cmd-shift-f", "workspace.find_in_files")
            .bind("cmd-shift-h", "workspace.replace_in_files")
            .bind("f4", "workspace.next_search_result")
            .bind("shift-f4", "workspace.previous_search_result")
            .bind("cmd-n", "workspace.new_tab")
            .bind("cmd-,", "workspace.open_settings")
            .bind("cmd-s", "workspace.save")
            .bind("shift-alt-f", "workspace.format_document")
            .bind("f9", "workspace.toggle_breakpoint")
            .bind("ctrl-f5", "workspace.run_last")
            .bind("ctrl-shift-f5", "workspace.stop_run")
            .bind("cmd-w", "workspace.close_active_tab")
            .bind("ctrl-tab", "workspace.activate_next_tab")
            .bind("ctrl-shift-tab", "workspace.activate_previous_tab")
            .bind("cmd-\\", "workspace.split_right")
            .bind("cmd-k cmd-\\", "workspace.split_down")
            .bind("cmd-k cmd-right", "workspace.focus_next_pane")
            .bind("cmd-k cmd-left", "workspace.focus_previous_pane")
            .bind("ctrl-cmd-right", "workspace.move_tab_to_next_pane")
            .bind("cmd-z", "editor.undo")
            .bind("cmd-shift-z", "editor.redo");
        let keymap = xm_editor::bind_default_keys(keymap);
        keymap.install(&registry, cx).unwrap();
        cx.set_global(registry);
        cx.set_global(keymap);

        let mut panels = SidePanelRegistry::default();
        panels
            .register(
                Explorer::ID,
                "Explorer",
                xm_icons::Icon::Files,
                Explorer::build(),
            )
            .unwrap();
        panels
            .register(
                SearchPanel::ID,
                "Search",
                xm_icons::Icon::Search,
                SearchPanel::build(),
            )
            .unwrap();
        panels
            .register(
                DebugPanel::ID,
                "Debug",
                xm_icons::Icon::Bug,
                DebugPanel::build(),
            )
            .unwrap();
        panels
            .register(
                TestsPanel::ID,
                "Tests",
                xm_icons::Icon::FlaskConical,
                TestsPanel::build(),
            )
            .unwrap();
        panels.set_buttons(Explorer::ID, Explorer::buttons());
        panels.set_buttons(SearchPanel::ID, SearchPanel::buttons());
        panels.set_buttons(TestsPanel::ID, TestsPanel::buttons());
        panels.set_buttons(DebugPanel::ID, DebugPanel::buttons());
        cx.set_global(panels);
        crate::grammars::know_rust(cx);
    });
    cx.add_window_view(Workspace::new)
}

/// With the pointer resting on the button `name`, its tooltip says `title`.
#[track_caller]
fn says_what_it_does(name: &'static str, title: &str, cx: &mut gpui::VisualTestContext) {
    let button = cx.debug_bounds(name).expect("the button is drawn");
    let tooltip: &'static str = format!("tooltip: {title}").leak();
    assert!(cx.debug_bounds(tooltip).is_none(), "{title} before");
    cx.simulate_mouse_move(button.center(), None, gpui::Modifiers::default());
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(1));
    cx.run_until_parked();
    assert!(cx.debug_bounds(tooltip).is_some(), "{name}: {title}");
}

#[gpui::test]
fn command_palette_filters_and_runs_an_action(cx: &mut TestAppContext) {
    let (workspace, cx) = open_workspace(cx);
    let is_open = |workspace: &Workspace| workspace.command_palette.is_some();

    cx.simulate_keystrokes("cmd-shift-p");
    workspace.read_with(cx, |workspace, _| assert!(is_open(workspace)));

    // "panel" only matches "Toggle Panel"; Enter runs it and closes the palette.
    cx.simulate_input("panel");
    cx.simulate_keystrokes("enter");
    workspace.read_with(cx, |workspace, _| {
        assert!(!is_open(workspace));
        assert!(!workspace.bottom_dock.is_visible());
        assert!(workspace.side_dock.is_visible());
    });

    // Keys still reach the workspace after the palette gave the focus back.
    cx.simulate_keystrokes("cmd-j");
    workspace.read_with(cx, |workspace, _| {
        assert!(workspace.bottom_dock.is_visible())
    });
}

/// An action handled by the application, not by the workspace, still runs from the palette.
#[gpui::test]
fn command_palette_switches_the_theme(cx: &mut TestAppContext) {
    let (_workspace, cx) = open_workspace(cx);
    let appearance =
        |cx: &mut gpui::VisualTestContext| cx.update(|_, cx| xm_theme::theme(cx).appearance);
    assert_eq!(appearance(cx), xm_theme::Appearance::Dark);

    cx.simulate_keystrokes("cmd-shift-p");
    cx.simulate_input("theme");
    cx.simulate_keystrokes("enter");
    assert_eq!(appearance(cx), xm_theme::Appearance::Light);
}

#[gpui::test]
fn command_palette_closes_with_escape_without_running_anything(cx: &mut TestAppContext) {
    let (workspace, cx) = open_workspace(cx);

    cx.simulate_keystrokes("cmd-shift-p");
    cx.simulate_keystrokes("down escape");
    workspace.read_with(cx, |workspace, _| {
        assert!(workspace.command_palette.is_none());
        assert!(workspace.side_dock.is_visible() && workspace.bottom_dock.is_visible());
    });
}

#[gpui::test]
fn selecting_a_panel_switches_it_or_toggles_the_dock(cx: &mut TestAppContext) {
    let (workspace, cx) = open_workspace(cx);
    // (id of the active panel, whether the side dock is visible)
    let state = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, _| {
            (
                workspace.active_panel().map(|id| id.to_string()),
                workspace.side_dock.is_visible(),
            )
        })
    };
    let select = |id: &'static str, cx: &mut gpui::VisualTestContext| {
        workspace.update(cx, |workspace, cx| workspace.select_panel(&id.into(), cx));
    };
    // The first registered panel is shown at startup.
    assert_eq!(state(cx), (Some("explorer".into()), true));

    select("search", cx); // another panel: switch, dock stays
    assert_eq!(state(cx), (Some("search".into()), true));

    select("search", cx); // the one on screen: hide the dock
    assert_eq!(state(cx), (Some("search".into()), false));

    select("explorer", cx); // dock hidden: show it with the chosen panel
    assert_eq!(state(cx), (Some("explorer".into()), true));

    // Hidden with the key binding, a click on the same entry brings it back.
    cx.simulate_keystrokes("cmd-b");
    select("explorer", cx);
    assert_eq!(state(cx), (Some("explorer".into()), true));
}

#[gpui::test]
fn untitled_tabs_are_numbered_and_numbers_are_not_reused(cx: &mut TestAppContext) {
    let (workspace, cx) = open_workspace(cx);
    let active_title = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, cx| {
            workspace
                .pane()
                .read(cx)
                .active_title()
                .map(|title| title.to_string())
        })
    };
    assert_eq!(active_title(cx), Some("Untitled-1".into()));

    cx.simulate_keystrokes("cmd-n");
    assert_eq!(active_title(cx), Some("Untitled-2".into()));

    cx.simulate_keystrokes("cmd-w cmd-w cmd-n");
    assert_eq!(active_title(cx), Some("Untitled-3".into()));

    // What the pane's `+` button does: it asks, and the workspace opens the tab.
    let pane = workspace.read_with(cx, |workspace, _| workspace.pane().clone());
    pane.update(cx, |_, cx| cx.emit(PaneEvent::NewTabRequested));
    cx.run_until_parked();
    assert_eq!(active_title(cx), Some("Untitled-4".into()));
}

#[gpui::test]
fn key_bindings_open_cycle_and_close_tabs(cx: &mut TestAppContext) {
    let (workspace, cx) = open_workspace(cx);
    let pane = workspace.read_with(cx, |workspace, _| workspace.area.pane.clone());
    // (number of tabs, index of the active one)
    let tabs = |cx: &mut gpui::VisualTestContext| {
        pane.read_with(cx, |pane, _| (pane.tab_count(), pane.active_index()))
    };
    assert_eq!(tabs(cx), (1, Some(0)));

    cx.simulate_keystrokes("cmd-n cmd-n");
    assert_eq!(tabs(cx), (3, Some(2)));

    cx.simulate_keystrokes("ctrl-tab");
    assert_eq!(tabs(cx), (3, Some(0)));
    cx.simulate_keystrokes("ctrl-shift-tab");
    assert_eq!(tabs(cx), (3, Some(2)));

    cx.simulate_keystrokes("cmd-w cmd-w cmd-w");
    assert_eq!(tabs(cx), (0, None));
    // Closing with nothing open is harmless.
    cx.simulate_keystrokes("cmd-w");
    assert_eq!(tabs(cx), (0, None));
}

/// Goes through the real path: keystroke -> keymap -> action -> handler on the workspace.
#[gpui::test]
fn key_bindings_toggle_the_docks(cx: &mut TestAppContext) {
    let (workspace, cx) = open_workspace(cx);
    let visible = |workspace: &Workspace| {
        (
            workspace.side_dock.is_visible(),
            workspace.bottom_dock.is_visible(),
        )
    };

    cx.simulate_keystrokes("cmd-b");
    workspace.read_with(cx, |workspace, _| {
        assert_eq!(visible(workspace), (false, true))
    });

    cx.simulate_keystrokes("cmd-j");
    workspace.read_with(cx, |workspace, _| {
        assert_eq!(visible(workspace), (false, false))
    });

    cx.simulate_keystrokes("cmd-b cmd-j");
    workspace.read_with(cx, |workspace, _| {
        assert_eq!(visible(workspace), (true, true))
    });
}

/// Where the keyboard focus is: `Some(index)` when the view of the active tab has it and
/// that tab is `index`, `None` when the active pane itself has it, having no tab.
#[gpui::test]
fn dragging_a_dock_past_its_minimum_hides_it_and_dragging_its_edge_shows_it(
    cx: &mut TestAppContext,
) {
    let (workspace, cx) = open_workspace(cx);
    let none = Modifiers::default();
    // (is visible, size) of the side dock and of the bottom dock.
    let docks = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, _| {
            let state = |dock: &Dock| (dock.is_visible(), dock.size_within(px(2000.0)));
            (state(&workspace.side_dock), state(&workspace.bottom_dock))
        })
    };
    let drag = |from: gpui::Point<Pixels>,
                to: &[gpui::Point<Pixels>],
                cx: &mut gpui::VisualTestContext| {
        cx.simulate_mouse_down(from, MouseButton::Left, none);
        for position in to {
            cx.simulate_mouse_move(*position, MouseButton::Left, none);
        }
        cx.simulate_mouse_up(*to.last().unwrap(), MouseButton::Left, none);
    };
    assert_eq!(docks(cx).0, (true, SIDE_DOCK_WIDTH));

    // The side dock's handle is on its right edge. Dragged to the left it follows, stops
    // at its minimum, and then goes.
    let left = sizes().rail_width + SURFACE_BORDER;
    let side = |width: f32| point(left + px(width), px(300.0));
    drag(side(262.0), &[side(200.0)], cx);
    assert_eq!(docks(cx).0, (true, px(200.0)));
    drag(side(202.0), &[side(100.0)], cx);
    assert_eq!(docks(cx).0, (true, SIDE_DOCK_LIMITS.min));
    drag(side(162.0), &[side(190.0), side(60.0)], cx);
    assert!(!docks(cx).0.0);
    // Its toggle brings it back as wide as it was when that drag started.
    cx.simulate_keystrokes("cmd-b");
    assert_eq!(docks(cx).0, (true, SIDE_DOCK_LIMITS.min));
    cx.simulate_keystrokes("cmd-b");

    // Hidden, its handle is on the left border of the editor area.
    drag(side(2.0), &[side(40.0)], cx);
    assert!(!docks(cx).0.0);
    drag(side(2.0), &[side(90.0), side(300.0)], cx);
    assert_eq!(docks(cx).0, (true, px(300.0)));

    // The bottom dock ends where the status bar begins; its handle is on its top edge.
    let viewport = cx.update(|window, _| window.viewport_size());
    let bottom = |height: f32| {
        point(
            px(700.0),
            viewport.height - sizes().status_bar_height - SURFACE_BORDER - px(height),
        )
    };
    assert_eq!(docks(cx).1, (true, BOTTOM_DOCK_HEIGHT));
    drag(bottom(202.0), &[bottom(30.0)], cx);
    assert_eq!(docks(cx).1, (false, BOTTOM_DOCK_HEIGHT));
    drag(bottom(2.0), &[bottom(150.0)], cx);
    assert_eq!(docks(cx).1, (true, px(150.0)));
}

#[gpui::test]
fn docks_and_editor_area_are_one_surface_in_the_frame(cx: &mut TestAppContext) {
    let (workspace, cx) = open_workspace(cx);
    let viewport = cx.update(|window, _| window.viewport_size());
    let sizes = sizes();
    let place = gpui::Bounds::from_corners(
        point(sizes.rail_width, sizes.title_bar_height),
        point(
            viewport.width - sizes.surface_margin,
            viewport.height - sizes.status_bar_height,
        ),
    );
    // Its place is the same with the docks and without them, and it is always filled: the
    // editor area takes what they leave.
    for keys in ["", "cmd-b", "cmd-j", "cmd-b"] {
        cx.simulate_keystrokes(keys);
        cx.run_until_parked();
        assert_eq!(cx.debug_bounds("surface").unwrap(), place, "after {keys:?}");
        workspace.read_with(cx, |workspace, _| {
            let (side, bottom) = (&workspace.side_dock, &workspace.bottom_dock);
            let taken = |dock: &Dock| match dock.is_visible() {
                true => dock.size_within(px(2000.0)) + RESIZE_HANDLE_SIZE,
                false => RESIZE_HANDLE_SIZE,
            };
            let (border, area) = (SURFACE_BORDER, workspace.area.bounds);
            assert_eq!(area.left(), place.left() + border + taken(side));
            assert_eq!(area.right(), place.right() - border);
            assert_eq!(area.top(), place.top() + border);
            assert_eq!(area.bottom(), place.bottom() - border - taken(bottom));
        });
    }
}

#[gpui::test]
fn the_bottom_dock_shows_its_panels_under_tabs(cx: &mut TestAppContext) {
    let (workspace, cx) = open_workspace(cx);
    // (whether the dock is on screen, its active panel, the panels with a view built)
    let state = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        workspace.read_with(cx, |workspace, _| {
            let built = workspace.bottom_panel_views.keys();
            let mut built: Vec<String> = built.map(|id| id.to_string()).collect();
            built.sort();
            (
                workspace.bottom_dock.is_visible(),
                workspace.active_bottom_panel().map(|id| id.to_string()),
                built,
            )
        })
    };
    let change = |id: &'static str, add: bool, cx: &mut gpui::VisualTestContext| {
        cx.update(|_, cx| {
            let registry = cx.default_global::<BottomPanelRegistry>();
            if add {
                let build = PlaceholderPanel::build(id);
                registry
                    .register(id, id, xm_icons::Icon::Info, build)
                    .unwrap();
            } else {
                assert!(registry.unregister(id));
            }
            cx.refresh_windows();
        });
    };
    let shown = |on_screen: bool, active: &str, built: &[&str]| {
        let built = built.iter().map(|id| (*id).to_owned()).collect();
        (on_screen, Some(active.to_owned()), built)
    };
    let click = |selector: &'static str, cx: &mut gpui::VisualTestContext| {
        let tab = cx.debug_bounds(selector).expect("drawn");
        cx.simulate_mouse_down(tab.center(), MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_up(tab.center(), MouseButton::Left, Modifiers::default());
    };
    workspace.update(cx, |workspace, cx| {
        if !workspace.bottom_dock.is_visible() {
            workspace.toggle_bottom_dock(cx);
        }
    });

    // No panel: the dock is there, empty.
    assert_eq!(state(cx), (true, None, Vec::new()));
    assert!(cx.debug_bounds("dock-tab-output").is_none());

    // The first panel registered is the one shown; a second waits behind its tab.
    change("output", true, cx);
    change("terminal", true, cx);
    assert_eq!(state(cx), shown(true, "output", &["output"]));
    let (output, terminal) = ("dock-tab-output", "dock-tab-terminal");
    let tab = |selector, cx: &mut gpui::VisualTestContext| cx.debug_bounds(selector).unwrap();
    assert!(tab(output, cx).right() <= tab(terminal, cx).left());
    click(terminal, cx);
    assert_eq!(state(cx), shown(true, "terminal", &["output", "terminal"]));

    // Hidden and shown again with its key, the dock shows the panel it had.
    cx.simulate_keystrokes("cmd-j");
    assert_eq!(state(cx), shown(false, "terminal", &["output", "terminal"]));
    cx.simulate_keystrokes("cmd-j");
    assert_eq!(state(cx), shown(true, "terminal", &["output", "terminal"]));
    // Choosing a panel shows the dock.
    cx.simulate_keystrokes("cmd-j");
    workspace.update(cx, |workspace, cx| {
        workspace.select_bottom_panel(&"output".into(), cx);
    });
    assert_eq!(state(cx), shown(true, "output", &["output", "terminal"]));

    // The active panel removed: the other takes its place. The last one removed: empty.
    change("output", false, cx);
    assert_eq!(state(cx), shown(true, "terminal", &["terminal"]));
    change("terminal", false, cx);
    assert_eq!(state(cx), (true, None, Vec::new()));
}

#[gpui::test]
fn each_bottom_panel_has_a_command_and_can_be_hidden(cx: &mut TestAppContext) {
    let (workspace, cx) = open_workspace(cx);
    // The terminal says how it takes the keyboard; the output does not.
    let focused_terminal = std::rc::Rc::new(std::cell::Cell::new(0));
    let focused = focused_terminal.clone();
    cx.update(|_, cx| {
        let registry = cx.default_global::<BottomPanelRegistry>();
        for (id, title) in [("output", "Output"), ("terminal", "Terminal")] {
            let build = PlaceholderPanel::build(title);
            registry
                .register(id, title, xm_icons::Icon::Info, build)
                .unwrap();
        }
        assert!(registry.set_focus("terminal", move |_, _, _| focused.set(focused.get() + 1)));
        assert!(!registry.set_focus("problems", |_, _, _| {}));
        cx.refresh_windows();
    });
    let commands = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        cx.update(|_, cx| {
            let actions = cx.global::<ActionRegistry>().iter();
            let shows =
                actions.filter(|entry| entry.id().starts_with("workspace.show_bottom_panel."));
            shows
                .map(|entry| entry.title().to_string())
                .collect::<Vec<_>>()
        })
    };
    // (whether the dock is on screen, its active panel, the hidden panels)
    let state = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        workspace.read_with(cx, |workspace, _| {
            let hidden = workspace.hidden_bottom_panels.iter();
            let mut hidden: Vec<String> = hidden.map(|id| id.to_string()).collect();
            hidden.sort();
            let active = workspace.active_bottom_panel().map(|id| id.to_string());
            (workspace.bottom_dock.is_visible(), active, hidden)
        })
    };
    let dock_has_keyboard = |cx: &mut gpui::VisualTestContext| {
        workspace.update_in(cx, |workspace, window, _| {
            workspace.bottom_dock_focus.is_focused(window)
        })
    };
    let menu = |cx: &mut gpui::VisualTestContext| {
        let strip = cx.debug_bounds("bottom-dock-tabs").expect("drawn");
        right_click(strip.center(), cx);
        cx.run_until_parked();
        workspace.read_with(cx, |workspace, cx| workspace.bottom_dock_menu_labels(cx))
    };
    let shown = |on_screen: bool, active: Option<&str>, hidden: &[&str]| {
        let hidden = hidden.iter().map(|id| (*id).to_owned()).collect();
        (on_screen, active.map(str::to_owned), hidden)
    };
    assert_eq!(commands(cx), ["Show Output Panel", "Show Terminal Panel"]);
    assert_eq!(state(cx), shown(true, Some("output"), &[]));

    // From the palette, with the dock hidden: the dock is back with that panel, which gets
    // the keyboard its own way.
    cx.simulate_keystrokes("cmd-j cmd-shift-p");
    cx.simulate_input("show terminal");
    cx.simulate_keystrokes("enter");
    assert_eq!(state(cx), shown(true, Some("terminal"), &[]));
    assert_eq!(focused_terminal.get(), 1);
    assert!(!dock_has_keyboard(cx));
    // A panel that has no way of its own: the dock takes the keyboard, and the keys of the
    // window still work from there.
    cx.simulate_keystrokes("cmd-shift-p");
    cx.simulate_input("show output");
    cx.simulate_keystrokes("enter");
    assert_eq!(state(cx), shown(true, Some("output"), &[]));
    assert!(dock_has_keyboard(cx));
    cx.simulate_keystrokes("cmd-j cmd-j");
    assert_eq!(state(cx), shown(true, Some("output"), &[]));

    // Hidden from the menu of the tab strip: the panel shown leaves its place to the next,
    // whose tab is now the first.
    assert_eq!(
        menu(cx),
        Some(vec!["Hide Output".into(), "Hide Terminal".into()])
    );
    let first = cx.debug_bounds("dock-tab-output").unwrap().left();
    cx.simulate_keystrokes("down enter");
    assert_eq!(state(cx), shown(true, Some("terminal"), &["output"]));
    assert_eq!(cx.debug_bounds("dock-tab-terminal").unwrap().left(), first);
    // The last one hidden: the dock stays, empty, and its menu brings them back.
    assert_eq!(
        menu(cx),
        Some(vec!["Show Output".into(), "Hide Terminal".into()])
    );
    cx.simulate_keystrokes("up enter");
    assert_eq!(state(cx), shown(true, None, &["output", "terminal"]));
    assert_eq!(
        menu(cx),
        Some(vec!["Show Output".into(), "Show Terminal".into()])
    );
    cx.simulate_keystrokes("escape");
    assert_eq!(state(cx), shown(true, None, &["output", "terminal"]));
    assert_eq!(menu(cx).map(|lines| lines.len()), Some(2));
    cx.simulate_keystrokes("down down enter");
    assert_eq!(state(cx), shown(true, Some("terminal"), &["output"]));
    assert_eq!(focused_terminal.get(), 2);
    // A hidden panel's command shows it again too.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.show_bottom_panel(&"output".into(), window, cx);
        workspace.show_bottom_panel(&"problems".into(), window, cx);
    });
    assert_eq!(state(cx), shown(true, Some("output"), &[]));

    // A panel that goes takes its command with it.
    cx.update(|_, cx| {
        assert!(
            cx.default_global::<BottomPanelRegistry>()
                .unregister("output")
        );
        cx.refresh_windows();
    });
    assert_eq!(commands(cx), ["Show Terminal Panel"]);
}

/// A panel that takes the keyboard when it is clicked.
struct KeyboardPanel(gpui::FocusHandle);

impl Render for KeyboardPanel {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().track_focus(&self.0).size_full()
    }
}

#[gpui::test]
fn a_hidden_side_dock_does_not_keep_the_keyboard(cx: &mut TestAppContext) {
    let folder = TestFolder::new("hidden-dock-keyboard", &["readme.md"]);
    let (workspace, cx) = open_workspace(cx);
    let explorer = explorer_of(&workspace, cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap()
    });
    cx.update(|_, cx| {
        let build = |_, _: &mut Window, cx: &mut App| -> AnyView {
            cx.new(|cx| KeyboardPanel(cx.focus_handle())).into()
        };
        let registry = cx.default_global::<SecondarySidePanelRegistry>();
        registry
            .register("chat", "Chat", xm_icons::Icon::Info, build)
            .unwrap();
        cx.refresh_windows();
    });
    // (the side dock is visible, the secondary one is, the active tab has the keyboard)
    let state = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        workspace.update_in(cx, |workspace, window, cx| {
            let in_tab = workspace
                .area
                .pane
                .read(cx)
                .focus_target()
                .is_focused(window);
            let side = workspace.side_dock.is_visible();
            (side, workspace.is_secondary_dock_shown(), in_tab)
        })
    };
    assert_eq!(state(cx), (true, true, true));

    // The keyboard in the Explorer: hiding the side dock gives it to the active tab, and
    // the keys of the window go on working.
    explorer.update_in(cx, |explorer, window, _| explorer.focus_tree(window));
    assert_eq!(state(cx), (true, true, false));
    cx.simulate_keystrokes("cmd-b");
    assert_eq!(state(cx), (false, true, true));
    cx.simulate_keystrokes("cmd-b");
    assert_eq!(state(cx), (true, true, true));

    // The same from a panel of the secondary side dock.
    let viewport = cx.update(|window, _| window.viewport_size());
    cx.simulate_click(
        point(viewport.width - px(40.0), px(300.0)),
        Modifiers::default(),
    );
    assert_eq!(state(cx), (true, true, false));
    cx.simulate_keystrokes("cmd-alt-b");
    assert_eq!(state(cx), (true, false, true));
    cx.simulate_keystrokes("cmd-alt-b");
    assert_eq!(state(cx), (true, true, true));
}

#[gpui::test]
fn the_secondary_side_dock_is_there_only_while_it_has_panels(cx: &mut TestAppContext) {
    let (workspace, cx) = open_workspace(cx);
    // (whether the dock is on screen, its active panel, the panels with a view built)
    let state = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        workspace.read_with(cx, |workspace, _| {
            let mut built: Vec<String> = workspace
                .secondary_panel_views
                .keys()
                .map(|id| id.to_string())
                .collect();
            built.sort();
            (
                workspace.is_secondary_dock_shown(),
                workspace.active_secondary_panel().map(|id| id.to_string()),
                built,
            )
        })
    };
    let change = |id: &'static str, add: bool, cx: &mut gpui::VisualTestContext| {
        cx.update(|_, cx| {
            let registry = cx.default_global::<SecondarySidePanelRegistry>();
            if add {
                let build = PlaceholderPanel::build(id);
                registry
                    .register(id, id, xm_icons::Icon::Info, build)
                    .unwrap();
            } else {
                assert!(registry.unregister(id));
            }
            cx.refresh_windows();
        });
    };
    let shown = |active: &str, built: &[&str]| {
        let built = built.iter().map(|id| (*id).to_owned()).collect();
        (true, Some(active.to_owned()), built)
    };

    // No panel: no dock, whatever its toggle says.
    assert_eq!(state(cx), (false, None, Vec::new()));
    cx.simulate_keystrokes("cmd-alt-b");
    assert_eq!(state(cx), (false, None, Vec::new()));
    cx.simulate_keystrokes("cmd-alt-b");

    // Its first panel brings it on screen; its key hides it and shows it again.
    change("chat", true, cx);
    assert_eq!(state(cx), shown("chat", &["chat"]));
    cx.simulate_keystrokes("cmd-alt-b");
    assert_eq!(state(cx), (false, Some("chat".into()), vec!["chat".into()]));
    cx.simulate_keystrokes("cmd-alt-b");
    assert_eq!(state(cx), shown("chat", &["chat"]));

    // Its handle is on its left edge: dragged it resizes the dock, and far enough to the
    // right hides it, at the size it had.
    let viewport = cx.update(|window, _| window.viewport_size());
    let width = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, _| {
            workspace.secondary_dock.size_within(px(2000.0))
        })
    };
    let right = viewport.width - sizes().surface_margin - SURFACE_BORDER;
    let edge = |width: f32| point(right - px(width), px(300.0));
    let none = Modifiers::default();
    let drag = |from: f32, to: f32, cx: &mut gpui::VisualTestContext| {
        cx.simulate_mouse_down(edge(from), MouseButton::Left, none);
        cx.simulate_mouse_move(edge(to), MouseButton::Left, none);
        cx.simulate_mouse_up(edge(to), MouseButton::Left, none);
    };
    assert_eq!(width(cx), SECONDARY_DOCK_WIDTH);
    drag(302.0, 400.0, cx);
    assert_eq!(width(cx), px(400.0));
    drag(402.0, 20.0, cx);
    assert!(!state(cx).0);
    drag(2.0, 250.0, cx);
    assert_eq!((state(cx).0, width(cx)), (true, px(250.0)));

    // A second panel waits to be chosen; both views are kept once built.
    change("outline", true, cx);
    assert_eq!(state(cx), shown("chat", &["chat"]));
    workspace.update(cx, |workspace, cx| {
        workspace.toggle_secondary_side_dock(cx);
        workspace.select_secondary_panel(&"outline".into(), cx);
    });
    assert_eq!(state(cx), shown("outline", &["chat", "outline"]));

    // The active panel removed: the other takes its place. The last one removed: no dock.
    change("outline", false, cx);
    assert_eq!(state(cx), shown("chat", &["chat"]));
    change("chat", false, cx);
    assert_eq!(state(cx), (false, None, Vec::new()));
    // The side dock was never involved.
    workspace.read_with(cx, |workspace, _| {
        assert_eq!(
            workspace.active_panel().map(|id| id.as_ref()),
            Some("explorer")
        );
    });
}

fn focused_tab(workspace: &Entity<Workspace>, cx: &mut gpui::VisualTestContext) -> Option<usize> {
    workspace.update_in(cx, |workspace, window, cx| {
        let pane = workspace.area.pane.read(cx);
        match pane.active_focus_handle() {
            Some(focus_handle) => {
                assert!(focus_handle.is_focused(window));
                pane.active_index()
            }
            None => {
                assert!(pane.focus_handle(cx).is_focused(window));
                None
            }
        }
    })
}

#[gpui::test]
fn the_focus_follows_the_active_tab(cx: &mut TestAppContext) {
    let (workspace, cx) = open_workspace(cx);
    // A new window starts in its first editor.
    assert_eq!(focused_tab(&workspace, cx), Some(0));

    cx.simulate_keystrokes("cmd-n cmd-n");
    assert_eq!(focused_tab(&workspace, cx), Some(2));
    cx.simulate_keystrokes("ctrl-tab");
    assert_eq!(focused_tab(&workspace, cx), Some(0));
    cx.simulate_keystrokes("ctrl-shift-tab");
    assert_eq!(focused_tab(&workspace, cx), Some(2));
    cx.simulate_keystrokes("cmd-w");
    assert_eq!(focused_tab(&workspace, cx), Some(1));

    // What a click on a tab, on its close button and on `+` do.
    let pane = workspace.read_with(cx, |workspace, _| workspace.area.pane.clone());
    pane.update(cx, |pane, cx| {
        pane.activate_tab(0);
        cx.emit(PaneEvent::ActiveTabChanged);
    });
    cx.run_until_parked();
    assert_eq!(focused_tab(&workspace, cx), Some(0));
    pane.update(cx, |pane, cx| {
        let view = pane.active_view().unwrap().entity_id();
        cx.emit(PaneEvent::CloseRequested(view));
    });
    cx.run_until_parked();
    assert_eq!(focused_tab(&workspace, cx), Some(0));
    pane.update(cx, |_, cx| cx.emit(PaneEvent::NewTabRequested));
    cx.run_until_parked();
    assert_eq!(focused_tab(&workspace, cx), Some(1));
}

#[gpui::test]
fn with_no_tabs_the_workspace_has_the_focus_and_its_shortcuts_work(cx: &mut TestAppContext) {
    let (workspace, cx) = open_workspace(cx);
    cx.simulate_keystrokes("cmd-w");
    assert_eq!(focused_tab(&workspace, cx), None);

    cx.simulate_keystrokes("cmd-b");
    workspace.read_with(cx, |workspace, _| {
        assert!(!workspace.side_dock.is_visible())
    });
    cx.simulate_keystrokes("cmd-n");
    assert_eq!(focused_tab(&workspace, cx), Some(0));
}

#[gpui::test]
fn closing_the_command_palette_returns_the_focus_to_the_editor(cx: &mut TestAppContext) {
    let (workspace, cx) = open_workspace(cx);
    let editor_is_focused = |cx: &mut gpui::VisualTestContext| {
        workspace.update_in(cx, |workspace, window, cx| {
            let focus_handle = workspace.area.pane.read(cx).active_focus_handle().cloned();
            focus_handle.is_some_and(|focus_handle| focus_handle.is_focused(window))
        })
    };

    cx.simulate_keystrokes("cmd-shift-p");
    assert!(!editor_is_focused(cx)); // the palette has it
    cx.simulate_keystrokes("escape");
    assert!(editor_is_focused(cx));

    // Also after running an action from it.
    cx.simulate_keystrokes("cmd-shift-p");
    cx.simulate_input("panel");
    cx.simulate_keystrokes("enter");
    assert!(editor_is_focused(cx));
    workspace.read_with(cx, |workspace, _| {
        assert!(!workspace.bottom_dock.is_visible())
    });
}

/// The editor is inside the workspace, so the workspace's shortcuts still reach it when the
/// editor holds the keyboard focus.
#[gpui::test]
fn workspace_shortcuts_work_while_an_editor_has_focus(cx: &mut TestAppContext) {
    let (workspace, cx) = open_workspace(cx);
    // A click in the middle of the editor area: the focus is, or stays, in the editor.
    let middle = cx.update(|window, _| {
        let size = window.viewport_size();
        gpui::point(size.width * 0.6, size.height * 0.4)
    });
    cx.simulate_click(middle, gpui::Modifiers::default());
    assert_eq!(focused_tab(&workspace, cx), Some(0));

    cx.simulate_keystrokes("cmd-b cmd-n");
    workspace.read_with(cx, |workspace, cx| {
        assert!(!workspace.side_dock.is_visible());
        assert_eq!(workspace.pane().read(cx).tab_count(), 2);
    });
}

#[gpui::test]
fn typing_marks_the_tab_of_that_editor_as_modified(cx: &mut TestAppContext) {
    let (workspace, cx) = open_workspace(cx);
    let pane = workspace.read_with(cx, |workspace, _| workspace.area.pane.clone());
    let marks = |cx: &mut gpui::VisualTestContext| -> Vec<bool> {
        pane.read_with(cx, |pane, _| {
            (0..pane.tab_count())
                .map(|index| pane.is_tab_modified(index))
                .collect()
        })
    };
    cx.simulate_keystrokes("cmd-n cmd-n ctrl-shift-tab");
    assert_eq!(marks(cx), [false, false, false]);

    // Typed text goes to the focused editor, the one in the middle tab.
    cx.simulate_input("x");
    assert_eq!(marks(cx), [false, true, false]);

    // The mark moves with its tab when the first one is closed, and new tabs start clean.
    cx.simulate_keystrokes("ctrl-shift-tab cmd-w cmd-n");
    assert_eq!(marks(cx), [true, false, false]);
}

/// The query is a real editor: what works in a document works there.
#[gpui::test]
fn the_palette_query_is_edited_like_any_text(cx: &mut TestAppContext) {
    use gpui::EntityInputHandler;
    let (workspace, cx) = open_workspace(cx);
    cx.simulate_keystrokes("cmd-shift-p");
    let palette = workspace.read_with(cx, |workspace, _| {
        workspace.command_palette.as_ref().unwrap().0.clone()
    });
    let editor = palette.read_with(cx, |palette, _| palette.query_editor().clone());
    let query =
        |cx: &mut gpui::VisualTestContext| editor.read_with(cx, |editor, _| editor.buffer().text());

    // Cursor movement: the missing letter goes in the middle.
    cx.simulate_input("pnel");
    cx.simulate_keystrokes("home right");
    cx.simulate_input("a");
    assert_eq!(query(cx), "panel");
    // Selection: a word is typed over.
    cx.simulate_keystrokes("end alt-shift-left");
    cx.simulate_input("x");
    assert_eq!(query(cx), "x");
    // Paste, over everything.
    cx.write_to_clipboard(gpui::ClipboardItem::new_string("side bar".into()));
    cx.simulate_keystrokes("cmd-a cmd-v");
    assert_eq!(query(cx), "side bar");
    // Composition, the way macOS sends a dead key and its letter.
    editor.update_in(cx, |editor, window, cx| {
        editor.replace_and_mark_text_in_range(None, "´", Some(1..1), window, cx);
        editor.replace_text_in_range(None, "é", window, cx);
    });
    assert_eq!(query(cx), "side baré");

    // The list follows the query all along: fix it and run the one match left.
    cx.simulate_keystrokes("backspace enter");
    workspace.read_with(cx, |workspace, _| {
        assert!(workspace.command_palette.is_none());
        assert!(!workspace.side_dock.is_visible());
    });
}

#[gpui::test]
fn opening_a_folder_makes_it_the_project(cx: &mut TestAppContext) {
    let folder = std::env::temp_dir().join(format!("xmide-open-folder-{}", std::process::id()));
    std::fs::create_dir_all(folder.join("my project")).unwrap();
    let (workspace, cx) = open_workspace(cx);
    // (name shown in the title bar, path of the project)
    let project = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, _| {
            let name = workspace.project_name().map(str::to_string);
            let path = workspace
                .project()
                .map(|project| project.entry(project.root()).path().to_path_buf());
            (name, path)
        })
    };
    let open = |path: &std::path::Path, cx: &mut gpui::VisualTestContext| {
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_folder(path, window, cx).is_ok()
        })
    };
    // Without a folder there is no project, and the tabs work as before.
    assert_eq!(project(cx), (None, None));

    assert!(open(&folder.join("my project"), cx));
    let real_path = std::fs::canonicalize(folder.join("my project")).unwrap();
    assert_eq!(
        project(cx),
        (Some("my project".into()), Some(real_path.clone()))
    );

    // A path that cannot be opened is refused and the project stays.
    assert!(!open(&folder.join("missing"), cx));
    assert_eq!(project(cx), (Some("my project".into()), Some(real_path)));

    // Another folder replaces it; the open tab is still there.
    assert!(open(&folder, cx));
    assert_eq!(
        project(cx).0,
        folder
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
    );
    workspace.read_with(cx, |workspace, cx| {
        assert_eq!(workspace.area.pane.read(cx).tab_count(), 1)
    });

    std::fs::remove_dir_all(&folder).unwrap();
}

#[gpui::test]
fn a_panel_view_is_built_when_first_shown_and_kept(cx: &mut TestAppContext) {
    let (workspace, cx) = open_workspace(cx);
    // The entity behind the view of each panel built so far.
    let views = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        workspace.read_with(cx, |workspace, _| {
            let view = |id| workspace.panel_view(id).map(|view| view.entity_id());
            (view("explorer"), view("search"))
        })
    };
    let select = |id: &'static str, cx: &mut gpui::VisualTestContext| {
        workspace.update(cx, |workspace, cx| workspace.select_panel(&id.into(), cx));
    };
    // Only the panel on screen exists.
    let (explorer, search) = views(cx);
    assert!(explorer.is_some() && search.is_none());

    select("search", cx);
    let (still_explorer, search) = views(cx);
    assert_eq!(still_explorer, explorer);
    assert!(search.is_some());

    // Back to the first one, and through a hidden dock: the same views, not new ones.
    select("explorer", cx);
    select("explorer", cx);
    select("search", cx);
    assert_eq!(views(cx), (explorer, search));
}

#[gpui::test]
fn the_rail_has_the_panels_of_plugins_after_a_divider(cx: &mut TestAppContext) {
    let (workspace, cx) = open_workspace(cx);
    cx.update(|_, cx| {
        let panels = cx.default_global::<SidePanelRegistry>();
        let build = |_, _: &mut Window, cx: &mut App| cx.new(|_| gpui::Empty).into();
        // Of the plugins', one has an icon, and the other a letter and a long name.
        for (plugin, title) in [("acme.one", "One"), ("acme.two", "A name with no room")] {
            let icon = PanelIcon::Owner {
                id: plugin.into(),
                name: plugin.into(),
            };
            panels.register(plugin, title, icon, build).unwrap();
        }
        // One of the IDE's that comes later still goes before them.
        let late = xm_icons::Icon::Logs;
        panels.register("late", "Late", late, build).unwrap();
        let frame = || image::Frame::new(image::RgbaImage::new(1, 1));
        let image = || std::sync::Arc::new(gpui::RenderImage::new(vec![frame()]));
        let (light, dark) = (image(), image());
        let icons = cx.default_global::<OwnerIcons>();
        icons.register("acme.one", OwnerIcon { light, dark });
        cx.refresh_windows();
    });
    cx.run_until_parked();
    let width = sizes().rail_width;
    let mut bottom = sizes().title_bar_height;
    let mut below = |what: String, cx: &mut gpui::VisualTestContext| {
        let bounds = cx.debug_bounds(what.clone().leak()).expect(&what);
        assert!(bounds.top() >= bottom, "{what} at {bounds:?}");
        bottom = bounds.bottom();
        // In the middle of the rail, and inside it.
        assert!((bounds.center().x - width / 2.0).abs() <= px(1.0), "{what}");
        assert!(
            bounds.left() >= px(0.0) && bounds.right() <= width,
            "{what}"
        );
    };
    let built_in = [
        Explorer::ID,
        SearchPanel::ID,
        DebugPanel::ID,
        TestsPanel::ID,
    ];
    for panel in built_in.into_iter().chain(["late"]) {
        below(format!("rail-icon-{panel}"), cx);
        below(format!("rail-label-{panel}"), cx);
    }
    below("rail-divider".into(), cx);
    for panel in ["acme.one", "acme.two"] {
        below(format!("rail-icon-{panel}"), cx);
        below(format!("rail-label-{panel}"), cx);
    }

    // A click shows a panel and, while it is on screen, hides it: only then it looks active.
    let entry = cx.debug_bounds("rail-entry-acme.one").unwrap().center();
    for shown in [true, false, true] {
        cx.simulate_click(entry, Modifiers::default());
        cx.run_until_parked();
        workspace.read_with(cx, |workspace, _| {
            assert_eq!(workspace.is_panel_on_screen(&"acme.one".into()), shown);
            assert!(!workspace.is_panel_on_screen(&Explorer::ID.into()));
        });
    }
}

#[gpui::test]
fn a_window_with_no_folder_and_no_tab_has_a_start_screen(cx: &mut TestAppContext) {
    let folder = TestFolder::new("start-screen", &["readme.md"]);
    let (workspace, cx) = open_new_window(cx);
    cx.update(|_, cx| {
        let build = |_, _: &mut Window, cx: &mut App| cx.new(|_| gpui::Empty).into();
        let bottom = cx.default_global::<BottomPanelRegistry>();
        let drawing = xm_icons::Icon::Terminal;
        bottom
            .register(TerminalPanel::ID, "Terminal", drawing, build)
            .unwrap();
    });
    let is_shown = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        workspace.read_with(cx, |workspace, cx| workspace.is_start_screen_shown(cx))
    };
    let docks = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, _| {
            let (side, bottom) = (&workspace.side_dock, &workspace.bottom_dock);
            (side.is_visible(), bottom.is_visible())
        })
    };
    let click = |id: &str, cx: &mut gpui::VisualTestContext| {
        let entry = format!("start-{id}");
        let at = cx.debug_bounds(entry.leak()).expect(id).center();
        cx.simulate_click(at, Modifiers::default());
        cx.run_until_parked();
    };

    // It has the whole surface, inside its border, and says the shortcuts there are.
    assert!(is_shown(cx));
    // A folder of this machine, of another, or in a container.
    for id in ["open_folder", "open_remote_folder", "open_container_folder"] {
        let entry = format!("start-workspace.{id}");
        assert!(cx.debug_bounds(entry.leak()).is_some(), "{id}");
    }
    assert_eq!(docks(cx), (false, false));
    let screen = cx.debug_bounds("start-screen").unwrap().size;
    let surface = cx.debug_bounds("surface").unwrap().size;
    let handle = RESIZE_HANDLE_SIZE;
    assert_eq!(
        screen.height,
        surface.height - SURFACE_BORDER * 2.0 - handle
    );
    assert!(cx.debug_bounds("start-workspace.open_folder").is_some());
    assert!(
        cx.debug_bounds("start-keys-workspace.new_tab").is_some(),
        "bound to cmd-n here"
    );
    let unbound = "start-keys-workspace.new_terminal";
    assert!(cx.debug_bounds(unbound).is_none());

    // In a window as small as they get it starts from the top, to scroll, and is not cut.
    let normal = cx.update(|window, _| window.viewport_size());
    cx.simulate_resize(gpui::size(px(480.0), px(320.0)));
    cx.run_until_parked();
    let surface = cx.debug_bounds("surface").unwrap();
    let first = cx.debug_bounds("start-workspace.open_folder").unwrap();
    // Under the name and the text, 91 pixels tall or more if that wraps, and the padding.
    assert!(first.top() >= surface.top() + SURFACE_BORDER + px(99.0));
    assert!(first.left() > surface.left() && first.right() < surface.right());
    cx.simulate_resize(normal);
    cx.run_until_parked();

    // It goes with a tab, by a click or the shortcut, and is back when that is closed.
    click("workspace.new_tab", cx);
    assert!(!is_shown(cx));
    assert_eq!(focused_tab(&workspace, cx), Some(0));
    cx.simulate_keystrokes("cmd-w");
    assert!(is_shown(cx));
    cx.simulate_keystrokes("cmd-n");
    assert!(!is_shown(cx));
    cx.simulate_keystrokes("cmd-w");

    click("workspace.toggle_command_palette", cx);
    workspace.read_with(cx, |workspace, _| {
        assert!(workspace.command_palette.is_some())
    });
    cx.simulate_keystrokes("escape");

    // A terminal is under it, in the bottom dock.
    click("workspace.new_terminal", cx);
    assert!(is_shown(cx));
    assert_eq!(docks(cx), (false, true));

    // With a folder there is none, also without a tab, and the docks are there.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap();
    });
    assert!(!is_shown(cx));
    assert_eq!(docks(cx), (true, true));
}

#[gpui::test]
fn the_panels_that_do_not_fit_in_the_rail_are_under_more(cx: &mut TestAppContext) {
    let (workspace, cx) = open_workspace(cx);
    cx.update(|_, cx| {
        let panels = cx.default_global::<SidePanelRegistry>();
        let build = |_, _: &mut Window, cx: &mut App| cx.new(|_| gpui::Empty).into();
        for (id, title) in [("acme.one", "One"), ("acme.two", "Two")] {
            let icon = PanelIcon::Owner {
                id: "acme".into(),
                name: "Acme Tools".into(),
            };
            panels.register(id, title, icon, build).unwrap();
        }
    });
    let width = px(1200.0);
    let menu = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, cx| {
            let menu = workspace.header_menu.as_ref()?.0.read(cx);
            Some((menu.labels(), menu.origins()))
        })
    };
    let names = |names: &[&str]| names.iter().map(|name| name.to_string()).collect();
    let press = |what: &'static str, cx: &mut gpui::VisualTestContext| {
        let at = cx.debug_bounds(what).expect(what).center();
        cx.simulate_click(at, Modifiers::default());
        cx.run_until_parked();
    };

    // With enough height there is no More.
    cx.simulate_resize(gpui::size(width, px(900.0)));
    cx.run_until_parked();
    assert!(cx.debug_bounds("rail-entry-more").is_none());

    // Room for the IDE's four and More.
    cx.simulate_resize(gpui::size(width, px(480.0)));
    cx.run_until_parked();
    let more = cx.debug_bounds("rail-entry-more").unwrap();
    let entries = cx.debug_bounds("rail-entries").unwrap();
    assert!(more.bottom() <= entries.bottom(), "{more:?} {entries:?}");
    let tests = cx.debug_bounds("rail-entry-tests").unwrap();
    assert_eq!(tests.bottom(), more.top());

    press("rail-entry-more", cx);
    let listed: (Vec<_>, Vec<_>) = (names(&["One", "Two"]), names(&["Acme Tools", "Acme Tools"]));
    assert_eq!(menu(cx), Some(listed));
    // The menu is beside the entry, and is closed by escape, by a click elsewhere and by
    // another one on More.
    let row = cx.debug_bounds("menu-row-0").unwrap();
    assert!(
        row.left() > more.right() && row.top() >= more.top(),
        "{row:?}"
    );
    cx.simulate_keystrokes("escape");
    assert_eq!(menu(cx), None);
    press("rail-entry-more", cx);
    cx.simulate_click(point(px(800.0), px(200.0)), Modifiers::default());
    assert_eq!(menu(cx), None);
    press("rail-entry-more", cx);
    press("rail-entry-more", cx);
    assert_eq!(menu(cx), None);

    // The one chosen is shown, and is on the rail, where it can be hidden as any other.
    press("rail-entry-more", cx);
    press("menu-row-1", cx);
    assert_eq!(menu(cx), None);
    let is_shown = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |it, _| it.is_panel_on_screen(&"acme.two".into()))
    };
    assert!(is_shown(cx));
    press("rail-entry-acme.two", cx);
    assert!(!is_shown(cx));
    press("rail-entry-more", cx);
    let (labels, _) = menu(cx).unwrap();
    assert_eq!(labels, ["Tests", "One"]);
}

#[gpui::test]
fn a_panel_sets_a_badge_and_removes_it(cx: &mut TestAppContext) {
    let (_workspace, cx) = open_workspace(cx);
    let set = |id: &str, count, cx: &mut gpui::VisualTestContext| {
        let set = cx.update(|_, cx| {
            let panels = cx.global_mut::<SidePanelRegistry>();
            let changed = panels.set_badge(id, count);
            let badge = panels.get("search").unwrap().badge;
            cx.refresh_windows();
            (changed, badge)
        });
        cx.run_until_parked();
        set
    };
    cx.run_until_parked();
    assert!(cx.debug_bounds("rail-badge-search").is_none());
    assert_eq!(set("search", Some(3), cx), (true, Some(3)));
    assert!(cx.debug_bounds("rail-badge-search").is_some());
    assert_eq!(set("search", Some(3), cx), (false, Some(3)));
    // The widest one is still inside the rail.
    assert_eq!(set("search", Some(1234), cx), (true, Some(1234)));
    let badge = cx.debug_bounds("rail-badge-search").unwrap();
    assert!(badge.right() <= sizes().rail_width, "{badge:?}");
    assert_eq!(set("nobody", Some(3), cx), (false, Some(1234)));
    assert_eq!(set("search", None, cx), (true, None));
}

#[gpui::test]
fn the_tabs_of_the_other_docks_show_the_badges_of_their_panels(cx: &mut TestAppContext) {
    let (_workspace, cx) = open_workspace(cx);
    cx.update(|_, cx| {
        let info = xm_icons::Icon::Info;
        // Two for each: the secondary side dock has tabs only with several panels.
        for (id, other) in [("log", "bottom"), ("chat", "secondary")] {
            let registry: &mut SidePanelRegistry = match other {
                "bottom" => cx.default_global::<BottomPanelRegistry>(),
                _ => cx.default_global::<SecondarySidePanelRegistry>(),
            };
            for id in [id, other] {
                let build = PlaceholderPanel::build(id);
                registry.register(id, id, info, build).unwrap();
            }
            assert!(registry.set_badge(id, Some(7)));
        }
        cx.refresh_windows();
    });
    cx.run_until_parked();
    for id in ["log", "chat"] {
        let bounds = |what: &str, cx: &mut gpui::VisualTestContext| {
            cx.debug_bounds(format!("{what}-{id}").leak())
        };
        let (tab, badge) = (bounds("dock-tab", cx), bounds("dock-tab-badge", cx));
        let (tab, badge) = (tab.unwrap(), badge.expect(id));
        assert!(tab.contains(&badge.origin) && tab.contains(&badge.bottom_right()));
    }
    for id in ["bottom", "secondary"] {
        let selector: &'static str = format!("dock-tab-badge-{id}").leak();
        assert!(cx.debug_bounds(selector).is_none());
    }
}

#[gpui::test]
fn the_active_tab_is_underlined_in_the_panes_and_in_the_docks(cx: &mut TestAppContext) {
    let (workspace, cx) = open_workspace(cx);
    cx.update(|_, cx| {
        let info = xm_icons::Icon::Info;
        for id in ["log", "other-log"] {
            let build = PlaceholderPanel::build(id);
            let bottom = cx.default_global::<BottomPanelRegistry>();
            bottom.register(id, id, info, build).unwrap();
        }
        for id in ["chat", "outline"] {
            let build = PlaceholderPanel::build(id);
            let secondary = cx.default_global::<SecondarySidePanelRegistry>();
            secondary.register(id, id, info, build).unwrap();
        }
    });
    cx.simulate_keystrokes("cmd-n cmd-n");
    workspace.update(cx, |workspace, cx| {
        workspace.pane().update(cx, |pane, cx| {
            pane.activate_tab(0);
            cx.notify();
        });
        workspace.bottom_dock.show();
        cx.notify();
    });
    cx.run_until_parked();

    for (active, height) in [
        ("tab-Untitled-1", crate::tabs::EDITOR_TABS_HEIGHT),
        ("dock-tab-log", crate::tabs::DOCK_TABS_HEIGHT),
        ("dock-tab-chat", crate::tabs::EDITOR_TABS_HEIGHT),
    ] {
        let tab = cx.debug_bounds(active).expect(active);
        let line: &'static str = format!("{active}-underline").leak();
        let line = cx.debug_bounds(line).expect(active);
        assert_eq!((line.left(), line.right()), (tab.left(), tab.right()));
        // Down to the line under the strip.
        assert_eq!(
            (line.bottom(), tab.size.height),
            (tab.bottom(), height - px(1.0))
        );
    }
    for other in ["dock-tab-other-log", "dock-tab-outline"] {
        assert!(cx.debug_bounds(other).is_some(), "{other}");
        let line: &'static str = format!("{other}-underline").leak();
        assert!(cx.debug_bounds(line).is_none(), "{other}");
    }
}

#[gpui::test]
fn an_unsaved_tab_has_a_dot_and_any_tab_is_closed_with_its_cross(cx: &mut TestAppContext) {
    let (workspace, cx) = open_workspace(cx);
    cx.simulate_keystrokes("cmd-n cmd-n");
    let titles = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        workspace.read_with(cx, |workspace, cx| {
            let pane = workspace.pane().read(cx);
            (0..pane.tab_count())
                .map(|index| pane.title(index).unwrap().to_string())
                .collect::<Vec<_>>()
        })
    };
    assert_eq!(titles(cx), ["Untitled-1", "Untitled-2", "Untitled-3"]);
    cx.simulate_input("x");
    cx.run_until_parked();
    let inside = |outer: &'static str, inner: &'static str, cx: &mut gpui::VisualTestContext| {
        let (outer, inner) = (
            cx.debug_bounds(outer).unwrap(),
            cx.debug_bounds(inner).unwrap(),
        );
        assert!(outer.contains(&inner.origin) && outer.contains(&inner.bottom_right()));
    };
    inside("tab-Untitled-3", "tab-close-Untitled-3", cx);
    inside("tab-close-Untitled-3", "tab-dot-Untitled-3", cx);
    assert!(cx.debug_bounds("tab-dot-Untitled-1").is_none());

    // A tab that is not active: its cross closes it without showing it first.
    let close = cx.debug_bounds("tab-close-Untitled-1").unwrap().center();
    cx.simulate_mouse_move(close, None, Modifiers::default());
    cx.simulate_click(close, Modifiers::default());
    assert_eq!(titles(cx), ["Untitled-2", "Untitled-3"]);
    workspace.read_with(cx, |workspace, cx| {
        assert_eq!(workspace.pane().read(cx).active_index(), Some(1));
    });
}

#[gpui::test]
fn the_search_field_of_the_title_bar_opens_the_search_in_its_place(cx: &mut TestAppContext) {
    let (workspace, cx) = open_workspace(cx);
    cx.run_until_parked();
    let field = cx.debug_bounds("title-search").unwrap();
    let viewport = cx.update(|window, _| window.viewport_size());
    assert!((field.center().x - viewport.width / 2.0).abs() <= px(1.0));
    assert!((field.center().y - sizes().title_bar_height / 2.0).abs() <= px(1.0));

    cx.simulate_click(field.center(), Modifiers::default());
    cx.run_until_parked();
    let palette = cx.debug_bounds("palette").unwrap();
    assert_eq!(palette.top(), field.top());
    assert!(palette.left() <= field.left() && palette.right() >= field.right());
    // It has the keyboard, and is over the field: a click outside closes it.
    cx.simulate_input("panel");
    workspace.read_with(cx, |workspace, cx| {
        let (palette, _) = workspace.search_everywhere.as_ref().unwrap();
        let query = palette.read(cx).query_editor().read(cx);
        assert_eq!(query.buffer().text(), "panel");
    });
    cx.simulate_click(point(px(5.0), px(300.0)), Modifiers::default());
    workspace.read_with(cx, |workspace, _| {
        assert!(workspace.search_everywhere.is_none())
    });

    // Its key opens it and closes it, and the keys of the other two are theirs still.
    let open = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, _| {
            let everywhere = workspace.search_everywhere.is_some();
            let finder = workspace.file_finder.is_some();
            (everywhere, finder, workspace.command_palette.is_some())
        })
    };
    cx.simulate_keystrokes("cmd-p");
    assert_eq!(open(cx), (true, false, false));
    cx.simulate_keystrokes("cmd-p");
    assert_eq!(open(cx), (false, false, false));
    cx.simulate_keystrokes("cmd-p cmd-shift-o");
    assert_eq!(open(cx), (false, true, false));
    cx.simulate_keystrokes("cmd-shift-p");
    assert_eq!(open(cx), (false, false, true));
    cx.simulate_keystrokes("escape");
    // The field says the key.
    assert!(cx.debug_bounds("title-search-keys").is_some());
    let keys = cx.update(|_, cx| {
        let keymap = cx.global::<xm_actions::Keymap>();
        let keys = keymap.keystrokes_for("workspace.search_everywhere");
        keys.map(|keys| xm_actions::display_keystrokes(keys))
    });
    assert_eq!(keys.as_deref(), Some("⌘P"));
}

#[gpui::test]
fn the_buttons_of_the_title_bar_show_and_hide_the_side_docks(cx: &mut TestAppContext) {
    let (workspace, cx) = open_workspace(cx);
    let click = |button: &'static str, cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        let bounds = cx.debug_bounds(button).expect(button);
        cx.simulate_click(bounds.center(), Modifiers::default());
        workspace.read_with(cx, |workspace, _| {
            let side = workspace.side_dock.is_visible();
            (side, workspace.is_secondary_dock_shown())
        })
    };
    // Without a panel for the secondary side dock there is nothing to show, and no button.
    assert_eq!(click("title-side-dock", cx), (false, false));
    assert_eq!(click("title-side-dock", cx), (true, false));
    assert!(cx.debug_bounds("title-secondary-dock").is_none());
    cx.update(|_, cx| {
        let registry = cx.default_global::<SecondarySidePanelRegistry>();
        let build = PlaceholderPanel::build("chat");
        let info = xm_icons::Icon::Info;
        registry.register("chat", "Chat", info, build).unwrap();
        cx.refresh_windows();
    });
    assert_eq!(click("title-secondary-dock", cx), (true, false));
    assert_eq!(click("title-secondary-dock", cx), (true, true));
    assert_eq!(click("title-side-dock", cx), (false, true));

    // A press on the rest of the bar is for moving the window: nothing changes.
    let empty = point(px(200.0), px(40.0));
    cx.simulate_click(empty, Modifiers::default());
    workspace.read_with(cx, |workspace, _| {
        assert!(!workspace.side_dock.is_visible() && workspace.command_palette.is_none());
    });
}

#[gpui::test]
fn the_side_panel_has_a_header_with_the_project_and_the_buttons_of_the_panel(
    cx: &mut TestAppContext,
) {
    let folder = TestFolder::new("panel-header", &["src/deep/main.rs", "readme.md"]);
    let (workspace, cx) = open_workspace(cx);
    cx.update(|_, cx| {
        let panels = cx.default_global::<SidePanelRegistry>();
        let icon = PanelIcon::Owner {
            id: "acme.one".into(),
            name: "One".into(),
        };
        let build = PlaceholderPanel::build("one");
        panels.register("acme.one", "One", icon, build).unwrap();
        assert!(!panels.set_buttons("nobody", Vec::new()));
    });
    let explorer = explorer_of(&workspace, cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap()
    });
    let click = |what: &'static str, cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        let bounds = cx.debug_bounds(what).expect(what);
        cx.simulate_click(bounds.center(), Modifiers::default());
        cx.run_until_parked();
    };

    // The Explorer's: New File, whose field has the keyboard, and Collapse All, which gives
    // up the name being typed.
    cx.simulate_click(explorer_row(0), Modifiers::default());
    cx.run_until_parked();
    cx.simulate_click(explorer_row(1), Modifiers::default());
    cx.run_until_parked();
    let open = ["src/", "  deep/", "    main.rs", "readme.md"];
    assert_eq!(explorer_rows(&explorer, cx), open);
    // A file has the picture of its name and a directory that of any, open or closed, all
    // at the same distance for a depth, so the names line up.
    let bounds =
        |what: &'static str, cx: &mut gpui::VisualTestContext| cx.debug_bounds(what).expect(what);
    let open_folder = bounds("explorer-icon-0-folder-open", cx);
    let rust = bounds("explorer-icon-2-rust", cx);
    let readme = bounds("explorer-icon-3-readme", cx);
    assert_eq!(open_folder.left(), readme.left());
    assert_eq!(open_folder.size, readme.size);
    assert!(rust.left() > bounds("explorer-icon-1-folder-open", cx).left());
    assert!(rust.top() > open_folder.bottom() && readme.top() > rust.bottom());
    click("explorer-new-file", cx);
    cx.simulate_input("new.rs");
    let rows = explorer_rows(&explorer, cx);
    assert!(rows.contains(&"    [new.rs]".to_string()), "{rows:?}");
    click("explorer-collapse-all", cx);
    assert_eq!(explorer_rows(&explorer, cx), ["src/", "readme.md"]);
    assert!(cx.debug_bounds("explorer-icon-0-folder").is_some());
    explorer.update_in(cx, |explorer, window, _| {
        assert!(explorer.is_tree_focused(window));
    });

    // What a button does is said after a moment with the pointer over it.
    let button = cx.debug_bounds("explorer-new-file").unwrap().center();
    cx.simulate_mouse_move(button, None, Modifiers::default());
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(2));
    cx.run_until_parked();
    assert!(cx.debug_bounds("tooltip").is_some());

    // The project's name has a menu, under it; escape closes it.
    let menu = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, cx| {
            let (menu, _) = workspace.header_menu.as_ref()?;
            Some(menu.read(cx).labels())
        })
    };
    let in_panel = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        cx.debug_bounds("project-switcher").unwrap().top() > sizes().title_bar_height
    };
    assert!(in_panel(cx));
    click("project-switcher", cx);
    let open = recent_folder_label(&folder.0.canonicalize().unwrap());
    let items = ["Open Folder...", &open, "Clear Recent"].map(String::from);
    assert_eq!(menu(cx), Some(items.to_vec()));
    cx.simulate_keystrokes("escape");
    assert_eq!(menu(cx), None);

    // The panel of a plugin has the same header.
    workspace.update(cx, |workspace, cx| {
        workspace.select_panel(&"acme.one".into(), cx)
    });
    assert!(in_panel(cx));
    click("project-switcher", cx);
    assert!(menu(cx).is_some());
    cx.simulate_keystrokes("escape");

    // As narrow as the panel gets, the name gives way to as many buttons as a plugin can have.
    cx.update(|_, cx| {
        let ids = ["one", "two", "three", "four"];
        let button = |id| {
            PanelButton::new(
                id,
                id,
                xm_icons::Icon::Plus,
                |_: &mut PlaceholderPanel, _, _| {},
            )
        };
        let panels = cx.default_global::<SidePanelRegistry>();
        assert!(panels.set_buttons("acme.one", ids.map(button).into()));
        cx.refresh_windows();
    });
    let side = |width: f32| {
        let left = sizes().rail_width + SURFACE_BORDER;
        point(left + px(width), px(300.0))
    };
    let none = Modifiers::default();
    cx.simulate_mouse_down(side(262.0), MouseButton::Left, none);
    cx.simulate_mouse_move(side(150.0), MouseButton::Left, none);
    cx.simulate_mouse_up(side(150.0), MouseButton::Left, none);
    cx.run_until_parked();
    let width = workspace.read_with(cx, |workspace, _| {
        workspace.side_dock.size_within(px(2000.0))
    });
    assert_eq!(width, SIDE_DOCK_LIMITS.min);
    let name = cx.debug_bounds("project-switcher").unwrap();
    let first = cx.debug_bounds("one").unwrap();
    let last = cx.debug_bounds("four").unwrap();
    assert!(
        name.right() <= first.left() && name.size.width >= px(18.0),
        "{name:?}"
    );
    assert!(last.right() <= side(160.0).x, "{last:?}");

    // Without the side panel it is in the title bar.
    workspace.update(cx, |workspace, cx| workspace.toggle_side_dock(cx));
    assert!(!in_panel(cx));
    click("project-switcher", cx);
    assert!(menu(cx).is_some());
}

#[gpui::test]
fn the_button_of_the_rail_switches_between_light_and_dark(cx: &mut TestAppContext) {
    use xm_theme::Appearance;
    let (_workspace, cx) = open_workspace(cx);
    cx.run_until_parked();
    let button = cx.debug_bounds("rail-theme").unwrap();
    let viewport = cx.update(|window, _| window.viewport_size());
    assert!(button.bottom() <= viewport.height - sizes().status_bar_height);
    for expected in [Appearance::Light, Appearance::Dark] {
        cx.simulate_click(button.center(), Modifiers::default());
        cx.run_until_parked();
        cx.update(|_, cx| assert_eq!(xm_theme::theme(cx).appearance, expected));
    }
}

#[gpui::test]
fn a_removed_panel_loses_its_view_and_its_place_on_screen(cx: &mut TestAppContext) {
    let (workspace, cx) = open_workspace(cx);
    let state = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        workspace.read_with(cx, |workspace, _| {
            let view = workspace.panel_view("search").map(|view| view.entity_id());
            (workspace.active_panel().map(|id| id.to_string()), view)
        })
    };
    let change = |add: bool, remove: bool, cx: &mut gpui::VisualTestContext| {
        cx.update(|_, cx| {
            let registry = cx.global_mut::<SidePanelRegistry>();
            assert!(!remove || registry.unregister("search"));
            if add {
                let build = SearchPanel::build();
                registry
                    .register("search", "Search", xm_icons::Icon::Search, build)
                    .unwrap();
            }
            cx.refresh_windows();
        });
    };
    workspace.update(cx, |workspace, cx| {
        workspace.select_panel(&"search".into(), cx);
    });
    let (active, first) = state(cx);
    assert_eq!(active.as_deref(), Some("search"));

    // Replaced before the window is drawn again: it stays on screen, with a new view.
    change(true, true, cx);
    let (active, second) = state(cx);
    assert_eq!(active.as_deref(), Some("search"));
    assert!(second.is_some() && second != first);

    // Removed: the first panel takes its place, and its view is not kept for later.
    change(false, true, cx);
    assert_eq!(state(cx), (Some("explorer".into()), None));
    change(true, false, cx);
    assert_eq!(state(cx), (Some("explorer".into()), None));
}

/// A folder in the system's temporary directory with these files (and the directories
/// leading to them), deleted when dropped.
struct TestFolder(std::path::PathBuf);

impl TestFolder {
    fn new(name: &str, files: &[&str]) -> Self {
        let folder = std::env::temp_dir().join(format!("xmide-{name}-{}", std::process::id()));
        for file in files {
            let path = folder.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "").unwrap();
        }
        Self(folder)
    }
}

impl Drop for TestFolder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The Explorer of a workspace, once the window has drawn it.
fn explorer_of(
    workspace: &Entity<Workspace>,
    cx: &mut gpui::VisualTestContext,
) -> Entity<Explorer> {
    cx.run_until_parked();
    workspace.read_with(cx, |workspace, _| {
        let view = workspace.panel_view("explorer").unwrap().clone();
        view.downcast::<Explorer>().unwrap()
    })
}

fn explorer_rows(explorer: &Entity<Explorer>, cx: &mut gpui::VisualTestContext) -> Vec<String> {
    cx.run_until_parked();
    explorer.read_with(cx, |explorer, cx| explorer.labels(cx))
}

/// The middle of the Explorer's row `index`: below the title bar, the panel's header and
/// the filter, to the right of the rail.
fn explorer_row(index: usize) -> gpui::Point<Pixels> {
    gpui::point(
        px(120.0),
        sizes().title_bar_height
            + SURFACE_BORDER
            + crate::panel_header::HEADER_HEIGHT
            + crate::explorer::FILTER_HEIGHT
            + sizes().row_height * (index as f32 + 0.5),
    )
}

#[gpui::test]
fn the_explorer_shows_the_project_and_directories_expand_on_click(cx: &mut TestAppContext) {
    let first = TestFolder::new(
        "explorer-a",
        &["src/deep/file.rs", "src/main.rs", "readme.md"],
    );
    let second = TestFolder::new("explorer-b", &["other.txt"]);
    let (workspace, cx) = open_workspace(cx);
    let explorer = explorer_of(&workspace, cx);
    let open = |folder: &TestFolder, cx: &mut gpui::VisualTestContext| {
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_folder(&folder.0, window, cx).unwrap()
        });
    };
    let click_row = |index, cx: &mut gpui::VisualTestContext| {
        cx.simulate_click(explorer_row(index), gpui::Modifiers::default());
    };
    // No folder: nothing to list (the panel shows its Open Folder prompt).
    assert!(explorer_rows(&explorer, cx).is_empty());

    open(&first, cx);
    assert_eq!(explorer_rows(&explorer, cx), ["src/", "readme.md"]);

    click_row(0, cx);
    assert_eq!(
        explorer_rows(&explorer, cx),
        ["src/", "  deep/", "  main.rs", "readme.md"]
    );
    click_row(1, cx);
    let all = ["src/", "  deep/", "    file.rs", "  main.rs", "readme.md"];
    assert_eq!(explorer_rows(&explorer, cx), all);
    // A click on a file leaves the tree alone (it opens the file, see below).
    click_row(2, cx);
    assert_eq!(explorer_rows(&explorer, cx), all);

    // The tree is as it was left after a visit to another panel.
    workspace.update(cx, |workspace, cx| {
        workspace.select_panel(&"search".into(), cx);
        workspace.select_panel(&"explorer".into(), cx);
    });
    assert_eq!(explorer_rows(&explorer, cx), all);

    // Collapsing a directory hides everything under it; reopening brings it back as it was.
    click_row(0, cx);
    assert_eq!(explorer_rows(&explorer, cx), ["src/", "readme.md"]);
    click_row(0, cx);
    assert_eq!(explorer_rows(&explorer, cx), all);

    // Another folder: its own tree, nothing expanded.
    open(&second, cx);
    assert_eq!(explorer_rows(&explorer, cx), ["other.txt"]);
    open(&first, cx);
    assert_eq!(explorer_rows(&explorer, cx), ["src/", "readme.md"]);
}

#[gpui::test]
fn the_explorer_follows_the_folder_when_the_window_is_activated_or_refreshed(
    cx: &mut TestAppContext,
) {
    let folder = TestFolder::new("explorer-refresh", &["src/main.rs", "readme.md"]);
    let (workspace, cx) = open_workspace(cx);
    let explorer = explorer_of(&workspace, cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap()
    });
    cx.simulate_click(explorer_row(0), Modifiers::default());
    let before = ["src/", "  main.rs", "readme.md"];
    assert_eq!(explorer_rows(&explorer, cx), before);

    // Another program works in the folder while the user is there.
    cx.deactivate_window();
    std::fs::write(folder.0.join("src/lib.rs"), "").unwrap();
    std::fs::write(folder.0.join("notes.txt"), "").unwrap();
    std::fs::remove_file(folder.0.join("readme.md")).unwrap();
    assert_eq!(explorer_rows(&explorer, cx), before);

    // Back in xmide the tree is up to date, with `src` still expanded.
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    let after = ["src/", "  lib.rs", "  main.rs", "notes.txt"];
    assert_eq!(explorer_rows(&explorer, cx), after);

    // Without leaving the window, the action does it.
    std::fs::remove_file(folder.0.join("notes.txt")).unwrap();
    assert_eq!(explorer_rows(&explorer, cx), after);
    cx.simulate_keystrokes("cmd-shift-p");
    cx.simulate_input("refresh");
    cx.simulate_keystrokes("enter");
    assert_eq!(explorer_rows(&explorer, cx), after[..3]);
}

#[gpui::test]
fn the_explorer_follows_the_folder_while_the_window_is_active(cx: &mut TestAppContext) {
    let folder = TestFolder::new("explorer-watch", &["src/main.rs", "docs/guide.md"]);
    let (workspace, cx) = open_workspace(cx);
    let explorer = explorer_of(&workspace, cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap()
    });
    cx.simulate_click(explorer_row(1), Modifiers::default());
    assert_eq!(explorer_rows(&explorer, cx), ["docs/", "src/", "  main.rs"]);

    // The system reports changes when it gets to them, and the workspace looks for its
    // reports every `WATCH_INTERVAL` of the test's clock: wait for both, for a while. A
    // long while: with the machine busy the system takes seconds to begin a watch.
    let rows_become = |expected: &[&str], cx: &mut gpui::VisualTestContext| {
        for _ in 0..1200 {
            std::thread::sleep(std::time::Duration::from_millis(50));
            cx.executor().advance_clock(project::WATCH_INTERVAL);
            cx.run_until_parked();
            if explorer_rows(&explorer, cx) == expected {
                return;
            }
        }
        panic!("the explorer shows {:?}", explorer_rows(&explorer, cx));
    };
    // In the root, and in a directory that was expanded.
    std::fs::write(folder.0.join("notes.txt"), "").unwrap();
    rows_become(&["docs/", "src/", "  main.rs", "notes.txt"], cx);
    std::fs::write(folder.0.join("src/lib.rs"), "").unwrap();
    rows_become(&["docs/", "src/", "  lib.rs", "  main.rs", "notes.txt"], cx);
    std::fs::remove_file(folder.0.join("src/main.rs")).unwrap();
    rows_become(&["docs/", "src/", "  lib.rs", "notes.txt"], cx);
}

#[gpui::test]
fn the_explorer_scrolls_a_long_tree(cx: &mut TestAppContext) {
    let names: Vec<String> = (0..300)
        .map(|number| format!("file-{number:03}.txt"))
        .collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let folder = TestFolder::new("explorer-long", &names);
    let (workspace, cx) = open_workspace(cx);
    let explorer = explorer_of(&workspace, cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap()
    });
    assert_eq!(explorer_rows(&explorer, cx).len(), 300);
    let scroll = |dy: f32, cx: &mut gpui::VisualTestContext| {
        cx.simulate_event(gpui::ScrollWheelEvent {
            position: explorer_row(3),
            delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.0), px(-dy))),
            modifiers: gpui::Modifiers::default(),
            touch_phase: gpui::TouchPhase::Moved,
        });
        cx.run_until_parked();
        explorer.read_with(cx, |explorer, _| explorer.scrolled())
    };
    assert_eq!(scroll(100.0, cx), 100.0);
    // Not past the end: 300 rows of 22 pixels do not fit, but there is a last one.
    let end = scroll(1.0e6, cx);
    assert!(end > 100.0 && end < 300.0 * 22.0);
    assert_eq!(scroll(-1.0e6, cx), 0.0);
}

// Symbolic links are made the Unix way here.
#[cfg(unix)]
#[gpui::test]
fn a_file_reached_through_another_path_goes_to_its_tab(cx: &mut TestAppContext) {
    let folder = TestFolder::new("same-file", &["sub/notes.txt", "other/notes.txt"]);
    std::os::unix::fs::symlink(folder.0.join("sub"), folder.0.join("link")).unwrap();
    let (workspace, cx) = open_workspace(cx);
    let tabs = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, cx| workspace.area.pane.read(cx).tab_count())
    };
    let open = |path: std::path::PathBuf, cx: &mut gpui::VisualTestContext| {
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_file(path, window, cx)
        });
        cx.run_until_parked();
    };
    let real = std::fs::canonicalize(&folder.0)
        .unwrap()
        .join("sub/notes.txt");
    open(real.clone(), cx);
    assert_eq!(tabs(cx), 2);

    // Through a symbolic link (the temporary folder itself is one on macOS), with `..`, or
    // with both: the same tab, which keeps the path it was opened with.
    open(folder.0.join("link/notes.txt"), cx);
    open(folder.0.join("other/../sub/notes.txt"), cx);
    assert_eq!(tabs(cx), 2);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.split_pane(Direction::Right, window, cx);
    });
    open(folder.0.join("link/../link/notes.txt"), cx);
    assert_eq!(panes_state(&workspace, cx), "[Untitled-1,notes.txt] | ");
    assert!(workspace.read_with(cx, |workspace, _| workspace.line_ending_of(&real).is_some()));

    // Another file of the same name is another tab.
    open(folder.0.join("other/notes.txt"), cx);
    assert_eq!(tabs(cx), 3);
    std::fs::remove_dir_all(&folder.0).unwrap();
}

#[gpui::test]
fn a_file_takes_the_place_of_the_untitled_tabs_never_typed_in(cx: &mut TestAppContext) {
    let folder = TestFolder::new("unused-untitled", &["a.txt", "b.txt", "c.txt", "d.txt"]);
    std::fs::write(folder.0.join("d.txt"), [0xff, 0xd8, 0xff]).unwrap();
    let (workspace, cx) = open_new_window(cx);
    let open = |name: &str, cx: &mut gpui::VisualTestContext| {
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_file(folder.0.join(name), window, cx)
        });
        cx.run_until_parked();
    };
    cx.simulate_keystrokes("cmd-n cmd-n");
    assert_eq!(panes_state(&workspace, cx), "[Untitled-1,Untitled-2]");

    // All those of the pane go, and the keyboard is in the file.
    open("a.txt", cx);
    assert_eq!(panes_state(&workspace, cx), "[a.txt]");
    assert_eq!(focused_tab(&workspace, cx), Some(0));

    // Going to a file that has its tab already opens nothing: the new tab stays.
    cx.simulate_keystrokes("cmd-n");
    open("a.txt", cx);
    assert_eq!(panes_state(&workspace, cx), "[a.txt,Untitled-3]");

    // One in another pane stays; the one of the pane the file opens in goes.
    cx.simulate_keystrokes("ctrl-tab cmd-\\");
    assert_eq!(
        panes_state(&workspace, cx),
        "a.txt,Untitled-3 | [Untitled-3]"
    );
    open("b.txt", cx);
    assert_eq!(panes_state(&workspace, cx), "a.txt,Untitled-3 | [b.txt]");

    // One that was typed in stays, also when what was typed is undone.
    cx.simulate_keystrokes("cmd-n");
    cx.simulate_input("x");
    open("c.txt", cx);
    let typed = "a.txt,Untitled-3 | [b.txt,Untitled-4,c.txt]";
    assert_eq!(panes_state(&workspace, cx), typed);
    workspace.update_in(cx, |workspace, _, cx| {
        let view = workspace.area.pane.read(cx).view(1).unwrap().clone();
        let editor = view.downcast::<Editor>().unwrap();
        editor.update(cx, |editor, cx| editor.undo(cx));
        assert!(!editor.read(cx).is_modified(cx));
    });

    // A file that cannot be shown has a tab as well, and takes the place of an unused one.
    cx.simulate_keystrokes("cmd-n");
    open("d.txt", cx);
    let undone = "a.txt,Untitled-3 | [b.txt,Untitled-4,c.txt,d.txt]";
    assert_eq!(panes_state(&workspace, cx), undone);
    assert_eq!(focused_tab(&workspace, cx), Some(3));
    std::fs::remove_dir_all(&folder.0).unwrap();
}

#[gpui::test]
fn clicking_a_file_in_the_explorer_opens_it_in_a_tab(cx: &mut TestAppContext) {
    let folder = TestFolder::new("open-files", &["notes.txt", "picture.bin"]);
    std::fs::write(folder.0.join("notes.txt"), "héllo\r\nworld\r\n").unwrap();
    std::fs::write(folder.0.join("picture.bin"), [0xff, 0xd8, 0xff]).unwrap();
    let (workspace, cx) = open_workspace(cx);
    let pane = workspace.read_with(cx, |workspace, _| workspace.area.pane.clone());
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap()
    });
    cx.run_until_parked();
    // (number of tabs, title of the active one)
    let tabs = |cx: &mut gpui::VisualTestContext| {
        pane.read_with(cx, |pane, _| {
            (
                pane.tab_count(),
                pane.active_title().map(|title| title.to_string()),
            )
        })
    };
    let click_row = |index, cx: &mut gpui::VisualTestContext| {
        cx.simulate_click(explorer_row(index), gpui::Modifiers::default());
    };
    let notes_path = std::fs::canonicalize(&folder.0).unwrap().join("notes.txt");
    assert_eq!(tabs(cx), (1, Some("Untitled-1".into())));

    // The file's text, exactly, in a new tab that has the keyboard.
    click_row(0, cx);
    assert_eq!(tabs(cx), (2, Some("notes.txt".into())));
    let editor = pane.read_with(cx, |pane, _| {
        pane.active_view()
            .unwrap()
            .clone()
            .downcast::<Editor>()
            .unwrap()
    });
    assert_eq!(
        editor.read_with(cx, |editor, _| editor.buffer().text()),
        "héllo\r\nworld\r\n"
    );
    assert_eq!(focused_tab(&workspace, cx), Some(1));
    cx.simulate_input("!");
    assert!(editor.read_with(cx, |editor, cx| editor.is_modified(cx)));
    // How its lines end is remembered.
    workspace.read_with(cx, |workspace, _| {
        assert_eq!(
            workspace.line_ending_of(&notes_path),
            Some(xm_project::LineEnding::CrLf)
        );
    });

    // Clicking it again goes back to its tab instead of opening another.
    cx.simulate_keystrokes("ctrl-tab");
    assert_eq!(tabs(cx), (2, Some("Untitled-1".into())));
    click_row(0, cx);
    assert_eq!(tabs(cx), (2, Some("notes.txt".into())));

    // A file that is not text gets a tab that says so.
    click_row(1, cx);
    assert_eq!(tabs(cx), (3, Some("picture.bin".into())));
    let message = pane.read_with(cx, |pane, cx| {
        let view = pane.active_view().unwrap().clone();
        view.downcast::<FileMessage>()
            .unwrap()
            .read(cx)
            .message()
            .to_string()
    });
    assert!(message.contains("not UTF-8"), "{message}");
    click_row(1, cx);
    assert_eq!(tabs(cx), (3, Some("picture.bin".into())));

    // Once its tab is closed, a file opens afresh, from disk.
    click_row(0, cx);
    cx.simulate_keystrokes("cmd-w");
    // It has the `!` typed above.
    cx.simulate_prompt_answer("Don't Save");
    cx.run_until_parked();
    assert_eq!(tabs(cx).0, 2);
    click_row(0, cx);
    assert_eq!(tabs(cx), (3, Some("notes.txt".into())));
    let reopened = pane.read_with(cx, |pane, _| {
        pane.active_view()
            .unwrap()
            .clone()
            .downcast::<Editor>()
            .unwrap()
    });
    assert!(!reopened.read_with(cx, |editor, cx| editor.is_modified(cx)));
}

#[gpui::test]
fn the_explorer_is_walked_with_the_keyboard(cx: &mut TestAppContext) {
    let folder = TestFolder::new("explorer-keys", &["src/main.rs", "readme.md"]);
    let (workspace, cx) = open_workspace(cx);
    let explorer = explorer_of(&workspace, cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap()
    });
    let selected = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        explorer.read_with(cx, |explorer, cx| explorer.selected_label(cx))
    };
    // A click on a directory selects it, and the keys go on from there.
    cx.simulate_click(explorer_row(0), Modifiers::default());
    assert_eq!(selected(cx).as_deref(), Some("src/"));
    cx.simulate_keystrokes("down");
    assert_eq!(selected(cx).as_deref(), Some("main.rs"));
    cx.simulate_keystrokes("down down");
    assert_eq!(selected(cx).as_deref(), Some("readme.md"));
    cx.simulate_keystrokes("up up");
    assert_eq!(selected(cx).as_deref(), Some("src/"));

    // Left collapses, Right expands, Enter toggles a directory.
    cx.simulate_keystrokes("left");
    assert_eq!(explorer_rows(&explorer, cx), ["src/", "readme.md"]);
    cx.simulate_keystrokes("right");
    assert_eq!(
        explorer_rows(&explorer, cx),
        ["src/", "  main.rs", "readme.md"]
    );
    cx.simulate_keystrokes("enter");
    assert_eq!(explorer_rows(&explorer, cx), ["src/", "readme.md"]);
    cx.simulate_keystrokes("enter");
    assert_eq!(
        explorer_rows(&explorer, cx),
        ["src/", "  main.rs", "readme.md"]
    );

    // Enter on a file opens it.
    cx.simulate_keystrokes("down enter");
    cx.run_until_parked();
    assert_eq!(active_tab(&workspace, cx).0, "main.rs");
}

#[gpui::test]
fn closing_the_folder_asks_first_and_its_tabs_come_back_with_it(cx: &mut TestAppContext) {
    let sessions = TestFolder::new("close-folder-sessions", &[]);
    let folder = TestFolder::new("close-folder", &["a.txt", "b.txt", "c.txt"]);
    let root = folder.0.canonicalize().unwrap();
    cx.update(|cx| cx.set_global(SessionStore(sessions.0.clone())));
    let (workspace, cx) = open_new_window(cx);
    let open = |cx: &mut gpui::VisualTestContext| {
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_folder(&root, window, cx).unwrap()
        });
        cx.run_until_parked();
    };
    let answer = |file: &str, button: &str, cx: &mut gpui::VisualTestContext| {
        let (message, _) = cx.pending_prompt().expect("there are unsaved changes");
        assert!(message.contains(file), "{message}");
        cx.simulate_prompt_answer(button);
        cx.run_until_parked();
    };
    open(cx);
    for name in ["a.txt", "b.txt", "c.txt"] {
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_file(root.join(name), window, cx)
        });
        if name != "c.txt" {
            cx.simulate_input(name);
        }
    }
    // The first file is in two panes, and is asked about once.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_file(root.join("a.txt"), window, cx);
        workspace.split_active_tab(Direction::Right, window, cx);
        workspace.toggle_breakpoint(&root.join("b.txt"), 0, cx);
    });
    cx.run_until_parked();
    let before = panes_state(&workspace, cx);

    // Cancelled on the second: everything is still open.
    cx.dispatch_action(CloseFolder);
    cx.run_until_parked();
    answer("a.txt", "Save", cx);
    answer("b.txt", "Cancel", cx);
    assert!(!cx.has_pending_prompt());
    assert!(workspace.read_with(cx, |it, _| it.project().is_some()));
    assert_eq!(
        panes_state(&workspace, cx).replace(['[', ']'], ""),
        before.replace(['[', ']'], "")
    );

    // As a new window then, with nothing of the folder.
    cx.dispatch_action(CloseFolder);
    cx.run_until_parked();
    answer("b.txt", "Don't Save", cx);
    workspace.read_with(cx, |workspace, cx| {
        assert!(workspace.is_start_screen_shown(cx));
        assert!(workspace.open_files.is_empty() && workspace.settings_project.is_none());
        assert_eq!(workspace.breakpoints.files().count(), 0);
        assert!(!workspace.side_dock.is_visible());
    });
    let read = |name: &str| std::fs::read_to_string(root.join(name)).unwrap();
    assert_eq!((read("a.txt"), read("b.txt")), ("a.txt".into(), "".into()));
    let available = cx.update(|window, cx| window.is_action_available(&CloseFolder, cx));
    assert!(!available);

    // Its tabs come back with it, in the panes they were in, the one that was not saved
    // too, as it is on disk.
    open(cx);
    assert_eq!(panes_state(&workspace, cx), "[a.txt,b.txt,c.txt] | a.txt");
    assert_eq!(modified_marks(&workspace, cx), [false; 4]);
    workspace.read_with(cx, |workspace, _| {
        assert_eq!(workspace.breakpoints.files().count(), 1);
        assert!(workspace.side_dock.is_visible());
    });
}

#[gpui::test]
fn quitting_asks_about_the_changes_of_every_window(cx: &mut TestAppContext) {
    let (first, window) = open_workspace(cx);
    window.simulate_input("one");
    let (second, window) = cx.add_window_view(Workspace::new);
    window.update(|window, cx| {
        second.update(cx, |it, cx| it.open_untitled_tab(window, cx));
    });
    window.simulate_input("two");
    let modified = |cx: &mut gpui::VisualTestContext| {
        let of = |it: &Entity<Workspace>, cx: &mut gpui::VisualTestContext| {
            it.read_with(cx, |it, cx| it.modified_views(cx).len())
        };
        (of(&first, cx), of(&second, cx))
    };
    assert_eq!(modified(window), (1, 1));
    window.update(|_, cx| quit(cx));
    window.run_until_parked();
    window.simulate_prompt_answer("Don't Save");
    window.run_until_parked();
    assert!(window.has_pending_prompt(), "about the other window");
    assert_eq!(modified(window), (1, 1));
    window.simulate_prompt_answer("Cancel");
    window.run_until_parked();
    assert_eq!(window.windows().len(), 2);
    assert_eq!(modified(window), (1, 1));
}

/// The files with a tab in a new window that opens `folder`, by name, as the session of the
/// folder has them; and how many windows are detached from it.
fn tabs_that_come_back(folder: &std::path::Path, cx: &mut TestAppContext) -> (Vec<String>, usize) {
    let (workspace, cx) = cx.add_window_view(Workspace::new);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(folder, window, cx).unwrap()
    });
    cx.run_until_parked();
    workspace.read_with(cx, |workspace, cx| {
        assert!(workspace.modified_views(cx).is_empty());
        let files = workspace.open_files.iter();
        let mut names: Vec<_> = files
            .map(|file| crate::file_tab::tab_title(&file.path))
            .collect();
        names.sort();
        (names, workspace.detached_window_count())
    })
}

#[gpui::test]
fn the_tabs_with_changes_come_back_after_quitting_or_closing_the_window(cx: &mut TestAppContext) {
    for quits in [true, false] {
        let sessions = TestFolder::new("quit-sessions", &[]);
        let names = ["a.txt", "b.txt", "c.txt", "d.txt"];
        let folder = TestFolder::new("quit-tabs", &names);
        let root = folder.0.canonicalize().unwrap();
        cx.update(|cx| cx.set_global(SessionStore(sessions.0.clone())));
        let (workspace, main) = open_new_window(cx);
        let main_window = main.update(|window, _| window.window_handle());
        workspace.update_in(main, |workspace, window, cx| {
            workspace.open_folder(&root, window, cx).unwrap()
        });
        main.run_until_parked();
        // All but c.txt have changes; d.txt is in a window of its own, where the user is.
        for name in names {
            workspace.update_in(main, |workspace, window, cx| {
                workspace.open_file(root.join(name), window, cx)
            });
            if name != "c.txt" {
                main.simulate_input("typed");
            }
        }
        main.dispatch_action(MoveTabToNewWindow);
        main.run_until_parked();
        let mut main = gpui::VisualTestContext::from_window(main_window, main);
        let leave = |cx: &mut gpui::VisualTestContext| {
            cx.update(|window, cx| match quits {
                true => quit(cx),
                false => workspace.update(cx, |workspace, cx| {
                    assert!(!workspace.window_should_close(window, cx));
                }),
            });
            cx.run_until_parked();
        };
        // What is asked about, answered with `answers`, by the letter of the file.
        let answer = |answers: &[(char, &str)], cx: &mut gpui::VisualTestContext| {
            let mut asked = String::new();
            while let Some((message, _)) = cx.pending_prompt() {
                let is_of = |name: &&(char, &str)| message.contains(&format!("{}.txt", name.0));
                let (name, button) = answers.iter().find(is_of).expect(&message);
                asked.push(*name);
                cx.simulate_prompt_answer(button);
                cx.run_until_parked();
            }
            asked
        };
        let state = |cx: &mut gpui::VisualTestContext| {
            workspace.read_with(cx, |workspace, cx| {
                let tabs = |pane: &Entity<Pane>| pane.read(cx).tab_count();
                let panes = workspace.all_panes();
                let tabs: usize = panes.iter().map(tabs).sum();
                (tabs, workspace.detached_window_count())
            })
        };

        // Cancelled at the last one: every tab is open, in both windows.
        leave(&mut main);
        // The window in use is asked about first: quitting brings the main one to the front.
        let (first, order) = match quits {
            true => ([('a', "Save"), ('b', "Don't Save"), ('d', "Cancel")], "abd"),
            false => ([('d', "Don't Save"), ('a', "Save"), ('b', "Cancel")], "dab"),
        };
        assert_eq!(answer(&first, &mut main), order);
        assert_eq!(state(&mut main), (4, 1));

        // The one that was saved is not asked about again. The last one asked about is in
        // the detached window, which is the one in use when they close.
        leave(&mut main);
        let rest = [('b', "Don't Save"), ('d', "Don't Save")];
        assert_eq!(answer(&rest, &mut main), "bd");
        let read = |name: &str| std::fs::read_to_string(root.join(name)).unwrap();
        assert_eq!((read("a.txt"), read("b.txt")), ("typed".into(), "".into()));
        cx.run_until_parked();
        let left = if quits { 2 } else { 0 };
        assert_eq!(cx.update(|cx| cx.windows().len()), left);

        let names = names.map(String::from).to_vec();
        assert_eq!(tabs_that_come_back(&root, cx), (names, 1), "quits: {quits}");
        cx.update(|cx| {
            for window in cx.windows() {
                let _ = window.update(cx, |_, window, _| window.remove_window());
            }
        });
        cx.run_until_parked();
    }
}

#[gpui::test]
fn what_is_changed_while_closing_asks_is_asked_about_too(cx: &mut TestAppContext) {
    let folder = TestFolder::new("quit-again", &["a.txt", "b.txt"]);
    let (workspace, cx) = open_new_window(cx);
    for name in ["a.txt", "b.txt"] {
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_file(folder.0.join(name), window, cx)
        });
        cx.simulate_input("one");
    }
    let asks = |file: &str, cx: &mut gpui::VisualTestContext| {
        let (message, _) = cx.pending_prompt().expect("there are unsaved changes");
        assert!(message.contains(file), "{message}");
    };
    assert!(!cx.simulate_close());
    cx.run_until_parked();
    asks("a.txt", cx);
    cx.simulate_prompt_answer("Save");
    cx.run_until_parked();
    asks("b.txt", cx);
    // As in another window, which the question does not cover.
    workspace.update(cx, |workspace, cx| {
        let view = workspace.open_files[0].views[0];
        let document = workspace.view_document(view, cx).unwrap();
        document.update(cx, |document, cx| document.replace(&[(0..0, "more")], cx));
    });
    cx.simulate_prompt_answer("Don't Save");
    cx.run_until_parked();
    asks("a.txt", cx);
    cx.simulate_prompt_answer("Save");
    cx.run_until_parked();
    let text = std::fs::read_to_string(folder.0.join("a.txt")).unwrap();
    assert_eq!(text, "moreone");
    assert_eq!(cx.windows().len(), 0);
}

#[gpui::test]
fn the_theme_is_the_one_of_the_settings_and_follows_its_file(cx: &mut TestAppContext) {
    let folder = TestFolder::new("themes", &["themes/Ocean.toml", "themes/notes.txt"]);
    let (settings, ocean) = (
        folder.0.join("settings.toml"),
        folder.0.join("themes/Ocean.toml"),
    );
    let write = |file: &std::path::Path, text: &str| std::fs::write(file, text).unwrap();
    write(
        &ocean,
        "appearance = 'dark'\ncolors.accent = '#0000ff'\ncolors.pink = 1",
    );
    write(&settings, "# mine\n[theme]\ndark = 'Ocean'\n");
    cx.update(|cx| {
        xm_theme::init(cx);
        let mut registry = xm_settings::SettingsRegistry::default();
        register_theme_settings(&mut registry).unwrap();
        init_settings(registry, Some(settings.clone()), cx);
        init_themes(Some(folder.0.join("themes")), cx);
    });
    // The name of the theme in use and its accent; and what was told since the last time.
    let state = |cx: &mut TestAppContext| {
        cx.executor().advance_clock(xm_settings::READ_INTERVAL);
        cx.run_until_parked();
        cx.update(|cx| {
            let theme = xm_theme::theme(cx).clone();
            let center = crate::notifications::NotificationCenter::global(cx);
            let told = center.update(cx, |center, cx| {
                let shown = center.shown().map(|(id, it)| (id, it.text.to_string()));
                let (ids, texts): (Vec<_>, Vec<_>) = shown.unzip();
                ids.into_iter().for_each(|id| center.dismiss(id, cx));
                texts.join(" ")
            });
            (theme.name.to_string(), theme.colors.accent, told)
        })
    };
    let blue = |shade: u32| gpui::Hsla::from(gpui::rgb(shade));
    let (dark, light) = (xm_theme::Theme::dark(), xm_theme::Theme::light());
    cx.update(|cx| {
        assert_eq!(
            xm_theme::theme(cx).name.as_ref(),
            "Ocean",
            "before any window"
        )
    });
    let (name, accent, told) = state(cx);
    assert_eq!((name.as_str(), accent), ("Ocean", blue(0x0000ff)));
    assert!(
        told.contains("Ocean.toml: 'colors.pink' is ignored"),
        "{told}"
    );

    // Its file is changed, and then is not TOML for a moment.
    write(&ocean, "appearance = 'dark'\ncolors.accent = '#0000aa'");
    assert_eq!(state(cx), ("Ocean".into(), blue(0x0000aa), String::new()));
    write(&ocean, "appearance = 'dark'\ncolors.accent = ");
    let (name, accent, told) = state(cx);
    assert_eq!((name.as_str(), accent), ("Ocean", blue(0x0000aa)));
    assert!(told.contains("Ocean.toml cannot be read: line 2"), "{told}");
    write(&ocean, "appearance = 'dark'\ncolors.accent = '#0000aa'");
    state(cx);

    // Toggle is kept in the settings, and comes back to the user's theme.
    cx.update(|cx| cx.dispatch_action(&xm_theme::ToggleTheme));
    assert_eq!(state(cx).0, light.name.as_ref());
    let text = std::fs::read_to_string(&settings).unwrap();
    assert!(text.starts_with("# mine") && text.contains("appearance = \"light\""));
    cx.update(|cx| cx.dispatch_action(&xm_theme::ToggleTheme));
    assert_eq!(state(cx).0, "Ocean");

    // One that cannot be is told once, and the built-in one is used.
    write(
        &settings,
        "theme = { appearance = 'light', light = 'Ocean' }",
    );
    let (name, _, told) = state(cx);
    assert_eq!(name, light.name.as_ref());
    assert!(told.contains("\"Ocean\" is not a light theme."), "{told}");
    write(&settings, "theme.dark = 'Ocean'");
    assert_eq!(state(cx).0, "Ocean");
    std::fs::remove_file(&ocean).unwrap();
    let (name, _, told) = state(cx);
    assert_eq!(name, dark.name.as_ref());
    assert!(told.contains("There is no dark theme \"Ocean\"."), "{told}");
    assert_eq!(state(cx).2, "");
    // And used as soon as it is there.
    write(&ocean, "appearance = 'dark'");
    assert_eq!(
        state(cx),
        ("Ocean".into(), dark.colors.accent, String::new())
    );

    // Where the settings cannot be written, the theme changes all the same.
    write(&settings, "theme = [");
    state(cx);
    cx.update(|cx| cx.dispatch_action(&xm_theme::ToggleTheme));
    let (name, _, told) = state(cx);
    assert_eq!(name, light.name.as_ref());
    assert!(told.contains("will not be kept"), "{told}");
}

#[gpui::test]
fn the_themes_to_choose_follow_their_folders_and_the_choice_is_written(cx: &mut TestAppContext) {
    let home = TestFolder::new("choices", &["themes/Paper.toml", "icon-themes/Empty/a.svg"]);
    let settings = home.0.join("settings.toml");
    let write = |file: &str, text: &str| std::fs::write(home.0.join(file), text).unwrap();
    write("themes/Paper.toml", "appearance = 'light'");
    cx.update(|cx| {
        xm_theme::init(cx);
        let mut registry = xm_settings::SettingsRegistry::default();
        register_theme_settings(&mut registry).unwrap();
        init_settings(registry, Some(settings.clone()), cx);
        init_themes(Some(home.0.join("themes")), cx);
        init_icon_themes(Some(home.0.join("icon-themes")), cx);
    });
    cx.run_until_parked();
    let changes = std::rc::Rc::new(std::cell::Cell::new(0));
    let count = changes.clone();
    cx.update(|cx| {
        cx.observe_global::<ThemeChoices>(move |_| count.set(count.get() + 1))
            .detach();
    });
    // The user's themes and the one in use, of colours and of icons.
    let state = |cx: &mut TestAppContext| {
        for _ in 0..2 {
            cx.executor().advance_clock(xm_settings::READ_INTERVAL);
            cx.run_until_parked();
        }
        let choices = cx.update(|cx| cx.global::<ThemeChoices>().clone());
        let text = |list: &ThemeList| format!("{} / {}", list.of_user.join(","), list.in_use);
        [text(&choices.colors), text(&choices.icons)]
    };
    assert_eq!(state(cx), ["Paper / xmide Dark", " / xmide Icons"]);
    assert_eq!(changes.get(), 0, "told only when something changes");

    // Some are added: one that cannot be read cannot be chosen.
    write("themes/Night.toml", "appearance = 'dark'");
    write("themes/Wrong.toml", "appearance = 'blue'");
    write("icon-themes/Empty/icons.toml", "");
    let added = ["Night,Paper / xmide Dark", "Empty / xmide Icons"];
    assert_eq!(state(cx), added);

    // A light one is chosen: it is the light theme, and that is the appearance in use.
    let choose = |name: &str, cx: &mut TestAppContext| {
        let name = SharedString::from(name.to_owned());
        cx.update(|cx| cx.dispatch_action(&ChooseTheme(name)));
    };
    choose("Paper", cx);
    cx.update(|cx| cx.dispatch_action(&ChooseIconTheme("Empty".into())));
    assert_eq!(state(cx), ["Night,Paper / Paper", "Empty / Empty"]);
    let written: toml::Table = std::fs::read_to_string(&settings).unwrap().parse().unwrap();
    let theme = written["theme"].as_table().unwrap();
    let value = |key: &str| theme.get(key).and_then(|it| it.as_str());
    let keys = ["appearance", "light", "icons", "dark"];
    let expected = [Some("light"), Some("Paper"), Some("Empty"), None];
    assert_eq!(keys.map(value), expected);
    choose("Night", cx);
    assert_eq!(state(cx)[0], "Night,Paper / Night");
    cx.update(|cx| cx.dispatch_action(&xm_theme::ToggleTheme));
    assert_eq!(state(cx)[0], "Night,Paper / Paper", "the light one it had");
    choose("xmide Dark", cx);
    assert_eq!(state(cx)[0], "Night,Paper / xmide Dark");

    // Those in use are removed.
    choose("Paper", cx);
    state(cx);
    std::fs::remove_file(home.0.join("themes/Paper.toml")).unwrap();
    std::fs::remove_dir_all(home.0.join("icon-themes/Empty")).unwrap();
    assert_eq!(state(cx), ["Night / xmide Light", " / xmide Icons"]);

    // It cannot be written: the user is told, and nothing changes.
    write("settings.toml", "theme = [");
    state(cx);
    choose("Night", cx);
    assert_eq!(state(cx)[0], "Night / xmide Light");
    let told = cx.update(|cx| {
        let center = crate::notifications::NotificationCenter::global(cx);
        let texts = center.read(cx).shown().map(|(_, it)| it.text.to_string());
        texts.collect::<Vec<_>>().join(" ")
    });
    assert!(told.contains("The theme could not be chosen"), "{told}");
}

#[gpui::test]
fn a_theme_is_created_from_the_one_in_use_and_its_file_opens(cx: &mut TestAppContext) {
    let home = TestFolder::new("create-theme", &["themes/Taken.toml"]);
    let settings = home.0.join("settings.toml");
    std::fs::write(home.0.join("themes/Taken.toml"), "appearance = 'dark'").unwrap();
    // The window first: it sets the built-in theme.
    let (workspace, cx) = open_workspace(cx);
    cx.update(|_, cx| {
        let mut registry = xm_settings::SettingsRegistry::default();
        register_theme_settings(&mut registry).unwrap();
        init_settings(registry, Some(settings.clone()), cx);
        init_themes(Some(home.0.join("themes")), cx);
    });
    cx.dispatch_action(xm_theme::ToggleTheme);
    cx.run_until_parked();
    // What the one row says, or why there is none.
    let row = |name: &str, cx: &mut gpui::VisualTestContext| {
        cx.simulate_keystrokes("cmd-a backspace");
        if !name.is_empty() {
            cx.simulate_input(name);
        }
        cx.run_until_parked();
        workspace.read_with(cx, |workspace, cx| {
            let (palette, _) = workspace.command_palette.as_ref().unwrap();
            let palette = palette.read(cx);
            let rows: Vec<_> = palette.rows().map(ToString::to_string).collect();
            rows.first()
                .cloned()
                .unwrap_or(palette.nothing_matches().to_string())
        })
    };
    cx.dispatch_action(CreateTheme);
    cx.run_until_parked();
    for (name, said) in [
        ("", "Type the name of the new theme"),
        ("taken", "There is a theme \"taken\" already"),
        ("xmide dark", "There is a theme \"xmide dark\" already"),
        ("a/b", "A name cannot have / or : nor start with a dot"),
        (".hidden", "A name cannot have / or : nor start with a dot"),
        ("  Mine  ", "Create \"Mine\" from \"xmide Light\""),
    ] {
        assert_eq!(row(name, cx), said, "{name:?}");
    }
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();

    // Its file is open, and it is the theme in use: the light one, as the one it came from.
    let file = home.0.join("themes/Mine.toml");
    let text = std::fs::read_to_string(&file).unwrap();
    assert_eq!(text, xm_theme::Theme::light().to_toml());
    assert!(workspace.update(cx, |workspace, cx| workspace.has_tab(&file, cx)));
    let in_use = cx.update(|_, cx| xm_theme::theme(cx).name.to_string());
    assert_eq!(in_use, "Mine");
    let written = std::fs::read_to_string(&settings).unwrap();
    assert!(written.contains("light = \"Mine\""), "{written}");
    let told = cx.update(|_, cx| {
        let center = crate::notifications::NotificationCenter::global(cx);
        center.read(cx).shown().count()
    });
    assert_eq!(told, 0, "nothing to tell");

    // Its saves are seen.
    workspace.update_in(cx, |workspace, window, cx| {
        let editor = workspace.pane().read(cx).active_view().cloned();
        let editor = editor.unwrap().downcast::<Editor>().unwrap();
        editor.update(cx, |editor, cx| {
            let at = editor.buffer().text().find("accent = ").unwrap() + 10;
            editor.set_selections(xm_text::Selection::new(at, at + 7).into(), cx);
        });
        window.focus(&editor.focus_handle(cx));
    });
    cx.simulate_input("#123456");
    cx.simulate_keystrokes("cmd-s");
    cx.executor().advance_clock(xm_settings::READ_INTERVAL);
    cx.run_until_parked();
    let accent = cx.update(|_, cx| xm_theme::colors(cx).accent);
    assert_eq!(accent, gpui::Hsla::from(gpui::rgb(0x123456)));
}

#[gpui::test]
fn the_explorer_draws_the_icon_a_plugin_gives_the_files_of_a_language(cx: &mut TestAppContext) {
    let folder = TestFolder::new("language-icons", &["a.card", "b.rs"]);
    let (workspace, cx) = open_workspace(cx);
    let explorer = explorer_of(&workspace, cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap()
    });
    assert_eq!(explorer_rows(&explorer, cx), ["a.card", "b.rs"]);
    let drawn = |name: &str, cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        let name: &'static str = format!("explorer-icon-{name}").leak();
        cx.debug_bounds(name).is_some()
    };
    // No plugin: the built-in set, which has nothing for a card.
    assert!(drawn("0-file", cx) && drawn("1-rust", cx));
    assert!(!drawn("0-cards/card", cx) && !drawn("1-cards/rust", cx));

    // A plugin comes with pictures for both languages: before the built-in set, with no
    // other reason to draw the tree again.
    cx.update(|_, cx| {
        let languages = cx.default_global::<LanguageIdRegistry>();
        languages.register("cards", "card", |name| name.ends_with(".card").then_some(5));
        languages.register("cards", "rust", |name| name.ends_with(".rs").then_some(3));
        let frame = || image::Frame::new(image::RgbaImage::new(1, 1));
        let image = || std::sync::Arc::new(gpui::RenderImage::new(vec![frame()]));
        for language in ["card", "rust"] {
            let icon = xm_icons::ThemeIcon {
                name: format!("cards/{language}").into(),
                light: image(),
                dark: image(),
            };
            cx.default_global::<crate::LanguageIcons>()
                .register("cards", language, icon);
        }
    });
    assert!(drawn("0-cards/card", cx) && drawn("1-cards/rust", cx));

    // It goes: the tree is drawn again without them.
    cx.update(|_, cx| {
        cx.default_global::<LanguageIdRegistry>()
            .unregister_owner("cards");
        cx.default_global::<crate::LanguageIcons>()
            .unregister_owner("cards");
    });
    cx.run_until_parked();
    let pictures =
        cx.update(|_, cx| ["a.card", "b.rs"].map(|name| crate::language_icon(name, cx).is_none()));
    assert_eq!(pictures, [true, true]);
}

#[gpui::test]
fn the_settings_say_whether_the_icon_theme_or_the_plugins_go_first(cx: &mut TestAppContext) {
    let home = TestFolder::new("icons-first", &["icon-themes/Mine/a.svg"]);
    let folder = TestFolder::new("icons-first-project", &["a.rs", "b.md"]);
    let settings = home.0.join("settings.toml");
    let write = |file: &std::path::Path, text: &str| std::fs::write(file, text).unwrap();
    write(
        &home.0.join("icon-themes/Mine/a.svg"),
        "<svg xmlns='http://www.w3.org/2000/svg' width='8' height='8'/>",
    );
    let theme = home.0.join("icon-themes/Mine/icons.toml");
    write(&theme, "extensions = { rs = 'a.svg' }");
    write(&settings, "theme.icons = 'Mine'");
    cx.update(|cx| {
        let mut registry = xm_settings::SettingsRegistry::default();
        register_theme_settings(&mut registry).unwrap();
        init_settings(registry, Some(settings.clone()), cx);
        init_icon_themes(Some(home.0.join("icon-themes")), cx);
        // A plugin with a picture for the files the theme has one for, and for others.
        let languages = cx.default_global::<LanguageIdRegistry>();
        languages.register("cards", "rust", |name| name.ends_with(".rs").then_some(3));
        languages.register("cards", "md", |name| name.ends_with(".md").then_some(3));
        let frame = || image::Frame::new(image::RgbaImage::new(1, 1));
        let image = || std::sync::Arc::new(gpui::RenderImage::new(vec![frame()]));
        for language in ["rust", "md"] {
            let icon = xm_icons::ThemeIcon {
                name: format!("cards/{language}").into(),
                light: image(),
                dark: image(),
            };
            let icons = cx.default_global::<crate::LanguageIcons>();
            icons.register("cards", language, icon);
        }
    });
    let (workspace, cx) = open_workspace(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap()
    });
    let drawn = |name: &str, cx: &mut gpui::VisualTestContext| {
        cx.executor().advance_clock(xm_settings::READ_INTERVAL);
        cx.run_until_parked();
        let name: &'static str = format!("explorer-icon-{name}").leak();
        cx.debug_bounds(name).is_some()
    };
    let first =
        |cx: &mut gpui::VisualTestContext| cx.update(|_, cx| themes::plugin_icons_first(cx));

    // The theme first, which is the default: the plugin's where the theme has none, before
    // the built-in one.
    assert!(drawn("0-a.svg", cx) && drawn("1-cards/md", cx));
    assert!(!drawn("0-cards/rust", cx) && !first(cx));

    // The plugins first, with no restart; and back.
    write(
        &settings,
        "theme.icons = 'Mine'\ntheme.icons_first = 'plugins'",
    );
    assert!(drawn("0-cards/rust", cx) && first(cx));
    write(
        &settings,
        "theme.icons = 'Mine'\ntheme.icons_first = 'theme'",
    );
    assert!(drawn("0-a.svg", cx) && !first(cx));
}

#[gpui::test]
fn the_explorer_draws_the_icon_theme_of_the_settings(cx: &mut TestAppContext) {
    let home = TestFolder::new("icon-theme", &["icon-themes/Mine/a.svg"]);
    let folder = TestFolder::new("icon-theme-project", &["a.rs", "b.md", "src/c.rs"]);
    let settings = home.0.join("settings.toml");
    let theme = home.0.join("icon-themes/Mine/icons.toml");
    let write = |file: &std::path::Path, text: &str| std::fs::write(file, text).unwrap();
    write(
        &home.0.join("icon-themes/Mine/a.svg"),
        "<svg xmlns='http://www.w3.org/2000/svg' width='8' height='8'/>",
    );
    write(&theme, "folder = 'a.svg'\nextensions = { rs = 'a.svg' }");
    write(&settings, "theme.icons = 'Mine'");
    cx.update(|cx| {
        let mut registry = xm_settings::SettingsRegistry::default();
        register_theme_settings(&mut registry).unwrap();
        init_settings(registry, Some(settings.clone()), cx);
        init_icon_themes(Some(home.0.join("icon-themes")), cx);
    });
    let (workspace, cx) = open_workspace(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap()
    });
    // The pictures of src, a.rs and b.md; and what was told since the last time.
    let state = |cx: &mut gpui::VisualTestContext| {
        cx.executor().advance_clock(xm_settings::READ_INTERVAL);
        cx.run_until_parked();
        let theme = cx.update(|_, cx| icon_themes::icon_theme(cx));
        let theme = theme.as_deref();
        let names = [
            xm_icons::folder_icon(false, theme).name(),
            xm_icons::file_icon("a.rs", theme, None, false).name(),
            xm_icons::file_icon("b.md", theme, None, false).name(),
        ];
        let told = cx.update(|_, cx| {
            let center = crate::notifications::NotificationCenter::global(cx);
            center.update(cx, |center, cx| {
                let shown = center.shown().map(|(id, it)| (id, it.text.to_string()));
                let (ids, texts): (Vec<_>, Vec<_>) = shown.unzip();
                ids.into_iter().for_each(|id| center.dismiss(id, cx));
                texts.join(" ")
            })
        });
        (names.join(" "), told)
    };
    let quiet = |names: &str| (names.to_string(), String::new());
    assert_eq!(state(cx), quiet("a.svg a.svg markdown"));
    for drawn in ["0-a.svg", "1-a.svg", "2-markdown"] {
        let drawn: &'static str = format!("explorer-icon-{drawn}").leak();
        assert!(cx.debug_bounds(drawn).is_some(), "{drawn}");
    }
    assert!(cx.debug_bounds("explorer-icon-2-a.svg").is_none());

    // The file of the theme changes, and then cannot be read for a moment.
    write(&theme, "extensions = { md = 'a.svg', rs = 'no.svg' }");
    let (names, told) = state(cx);
    assert_eq!(names, "folder rust a.svg");
    assert!(told.contains("no.svg: there is no such file"), "{told}");
    let drawn = cx.debug_bounds("explorer-icon-2-a.svg");
    assert!(drawn.is_some(), "the Explorer is drawn again");
    write(&theme, "extensions = ");
    let (names, told) = state(cx);
    assert_eq!(names, "folder rust a.svg");
    assert!(told.contains("\"Mine\" cannot be read: line 1"), "{told}");

    // Another theme is chosen, which is not there until later; and the built-in set.
    for name in ["Other", "../icon-themes/Mine"] {
        write(&settings, &format!("theme.icons = '{name}'"));
        let (names, told) = state(cx);
        assert_eq!(names, "folder rust markdown");
        assert!(told.contains("There is no icon theme"), "{told}");
    }
    write(&theme, "folder = 'a.svg'");
    write(&settings, "theme.icons = 'Mine'");
    assert_eq!(state(cx), quiet("a.svg rust markdown"));
    write(&settings, "");
    assert_eq!(state(cx), quiet("folder rust markdown"));
}

#[gpui::test]
fn the_folders_opened_last_are_kept_and_opened_again(cx: &mut TestAppContext) {
    let sessions = TestFolder::new("recent-sessions", &[]);
    let folders = TestFolder::new("recent", &["a/a.txt", "b/b.txt", "c/c.txt"]);
    let root = folders.0.canonicalize().unwrap();
    let [a, b, c] = ["a", "b", "c"].map(|name| root.join(name));
    cx.update(|cx| {
        cx.set_global(SessionStore(sessions.0.clone()));
        RecentFolders::init(cx);
    });
    let (workspace, cx) = open_workspace(cx);
    let recent = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        cx.update(|_, cx| RecentFolders::folders(cx).to_vec())
    };
    let name = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |it, _| it.project_name().unwrap().to_string())
    };
    let clears = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        cx.update(|window, cx| window.is_action_available(&ClearRecent, cx))
    };
    assert!(recent(cx).is_empty() && !clears(cx));
    // However it is spelled, a folder is there once.
    for folder in [&a, &b, &c, &root.join("a/../b")] {
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_folder(folder, window, cx).unwrap()
        });
    }
    assert_eq!(recent(cx), [&b, &c, &a].map(Clone::clone));

    // Chosen from the list; what was typed stays in its tab, as with Open Folder.
    cx.simulate_input("draft");
    cx.dispatch_action(OpenRecent(a.clone().into()));
    assert_eq!(recent(cx), [&a, &b, &c].map(Clone::clone));
    assert_eq!(name(cx), "a");
    assert!(modified_marks(&workspace, cx).contains(&true));

    // One that is gone is told and leaves the list; the open folder stays.
    std::fs::remove_dir_all(&c).unwrap();
    cx.dispatch_action(OpenRecent(c.into()));
    assert_eq!(recent(cx), [&a, &b].map(Clone::clone));
    assert_eq!(name(cx), "a");
    let told = cx.update(|_, cx| {
        let shown = crate::notifications::NotificationCenter::global(cx);
        let texts = shown.read(cx).shown().map(|(_, it)| it.text.to_string());
        texts.collect::<Vec<_>>().join(" ")
    });
    assert!(told.contains("is not there any more"), "{told}");

    // The next run has them, and none after Clear Recent.
    cx.update(|_, cx| RecentFolders::init(cx));
    assert_eq!(recent(cx), [&a, &b].map(Clone::clone));
    assert!(clears(cx));
    cx.dispatch_action(ClearRecent);
    assert!(recent(cx).is_empty() && !clears(cx));
    cx.update(|_, cx| RecentFolders::init(cx));
    assert!(recent(cx).is_empty());
}

#[gpui::test]
fn new_files_and_folders_are_named_in_the_explorer(cx: &mut TestAppContext) {
    let folder = TestFolder::new("explorer-new", &["src/main.rs", "readme.md"]);
    let (workspace, cx) = open_workspace(cx);
    let explorer = explorer_of(&workspace, cx);
    // No folder: nothing to create in.
    cx.dispatch_action(NewFile);
    assert!(explorer_rows(&explorer, cx).is_empty());
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap()
    });

    // In the selected directory, first; a name in use or not valid is said under the field.
    cx.simulate_click(explorer_row(0), Modifiers::default());
    cx.dispatch_action(NewFile);
    assert_eq!(
        explorer_rows(&explorer, cx),
        ["src/", "  []", "  main.rs", "readme.md"]
    );
    cx.simulate_input("main.rs");
    let clash = "  ! A file or folder named 'main.rs' already exists here.";
    assert_eq!(
        explorer_rows(&explorer, cx),
        ["src/", "  [main.rs]", clash, "  main.rs", "readme.md"]
    );
    cx.simulate_keystrokes("enter");
    assert_eq!(explorer_rows(&explorer, cx)[2], clash);
    for (name, error) in [
        ("a/b", "A name cannot contain '/'."),
        ("..", "'..' is not a valid name."),
    ] {
        cx.simulate_keystrokes("cmd-a backspace");
        cx.simulate_input(name);
        cx.simulate_keystrokes("enter");
        assert_eq!(explorer_rows(&explorer, cx)[2], format!("  ! {error}"));
    }
    assert!(!folder.0.join("src/a").exists());

    // Enter creates the file and opens it.
    cx.simulate_keystrokes("cmd-a backspace");
    cx.simulate_input("lib.rs");
    cx.simulate_keystrokes("enter");
    assert_eq!(
        explorer_rows(&explorer, cx),
        ["src/", "  lib.rs", "  main.rs", "readme.md"]
    );
    assert!(folder.0.join("src/lib.rs").is_file());
    assert_eq!(active_tab(&workspace, cx).0, "lib.rs");

    // With a file selected, the new entry goes beside it.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.start_new_entry(true, window, cx)
    });
    cx.simulate_input("util");
    cx.simulate_keystrokes("enter");
    assert_eq!(
        explorer_rows(&explorer, cx),
        ["src/", "  util/", "  lib.rs", "  main.rs", "readme.md"]
    );
    assert!(folder.0.join("src/util").is_dir());
    let selected = explorer.read_with(cx, |explorer, cx| explorer.selected_label(cx));
    assert_eq!(selected.as_deref(), Some("util/"));

    // Escape gives up; so does Enter with no name.
    cx.dispatch_action(NewFile);
    cx.simulate_input("gone.txt");
    cx.simulate_keystrokes("escape");
    assert_eq!(explorer_rows(&explorer, cx).len(), 5);
    assert!(!folder.0.join("src/util/gone.txt").exists());
    cx.dispatch_action(NewFolder);
    cx.simulate_keystrokes("enter");
    assert_eq!(explorer_rows(&explorer, cx).len(), 5);
}

#[gpui::test]
fn new_files_go_in_the_folder_that_is_open_also_with_the_explorer_hidden(cx: &mut TestAppContext) {
    let first = TestFolder::new("new-hidden-a", &["deep/er/x.txt", "src/main.rs"]);
    let second = TestFolder::new("new-hidden-b", &["b.txt"]);
    let (workspace, cx) = open_workspace(cx);
    let explorer = explorer_of(&workspace, cx);
    let open = |path: &std::path::Path, cx: &mut gpui::VisualTestContext| {
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_folder(path, window, cx).unwrap()
        });
        cx.run_until_parked();
    };
    let hide = |cx: &mut gpui::VisualTestContext| {
        workspace.update(cx, |workspace, cx| {
            assert!(workspace.side_dock.is_visible());
            workspace.toggle_side_dock(cx);
        });
        cx.run_until_parked();
    };
    let create = |name: &str, cx: &mut gpui::VisualTestContext| {
        cx.simulate_input(name);
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
    };

    // Nothing selected: in the project's folder. Then in the one selected before hiding.
    open(&first.0, cx);
    hide(cx);
    cx.dispatch_action(NewFile);
    create("top.txt", cx);
    assert!(first.0.join("top.txt").is_file());
    let rows = explorer_rows(&explorer, cx);
    let src = rows.iter().position(|row| row == "src/").unwrap();
    cx.simulate_click(explorer_row(src), Modifiers::default());
    hide(cx);
    cx.dispatch_action(NewFolder);
    create("bin", cx);
    assert!(first.0.join("src/bin").is_dir());

    // What was selected is of no use in another folder, opened with the Explorer hidden.
    hide(cx);
    open(&second.0, cx);
    if workspace.read_with(cx, |workspace, _| workspace.side_dock.is_visible()) {
        hide(cx);
    }
    cx.dispatch_action(NewFile);
    create("c.txt", cx);
    assert!(second.0.join("c.txt").is_file());
}

#[gpui::test]
fn the_files_chosen_are_opened_with_or_without_a_folder(cx: &mut TestAppContext) {
    let folder = TestFolder::new("open-files", &["a.txt", "b.txt", "in/c.txt"]);
    let (workspace, cx) = open_new_window(cx);
    let open = |names: &[&str], cx: &mut gpui::VisualTestContext| {
        let paths: Vec<_> = names.iter().map(|name| folder.0.join(name)).collect();
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_files(&paths, window, cx)
        });
        cx.run_until_parked();
        workspace.read_with(cx, |workspace, cx| {
            let pane = workspace.pane().read(cx);
            (pane.tab_count(), pane.active_title().unwrap().to_string())
        })
    };
    assert_eq!(open(&["a.txt", "b.txt"], cx), (2, "b.txt".into()));
    // One that is open has its tab already.
    assert_eq!(open(&["b.txt", "a.txt"], cx), (2, "a.txt".into()));
    let inside = folder.0.join("in");
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&inside, window, cx).unwrap()
    });
    let (count, title) = open(&["in/c.txt", "b.txt"], cx);
    assert_eq!(title, "b.txt", "from outside the folder too");
    assert!(count >= 2);
}

#[gpui::test]
fn entries_are_renamed_in_the_explorer_and_their_tabs_follow(cx: &mut TestAppContext) {
    let folder = TestFolder::new(
        "explorer-rename",
        &["src/main.rs", "src/lib.rs", "readme.md"],
    );
    let (workspace, cx) = open_workspace(cx);
    let explorer = explorer_of(&workspace, cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap()
    });
    let root = std::fs::canonicalize(&folder.0).unwrap();
    let is_open = |path: &str, cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, _| {
            workspace.line_ending_of(root.join(path)).is_some()
        })
    };
    cx.simulate_click(explorer_row(0), Modifiers::default());
    cx.simulate_click(explorer_row(2), Modifiers::default());
    assert_eq!(active_tab(&workspace, cx).0, "main.rs");

    // The field takes the entry's place, the name without its extension selected.
    cx.dispatch_action(RenameEntry);
    assert_eq!(
        explorer_rows(&explorer, cx),
        ["src/", "  lib.rs", "  [main.rs]", "readme.md"]
    );
    cx.simulate_input("app");
    assert_eq!(explorer_rows(&explorer, cx)[2], "  [app.rs]");

    // A name in use, or not valid, is said and changes nothing.
    for (name, error) in [
        (
            "lib.rs",
            "A file or folder named 'lib.rs' already exists here.",
        ),
        ("..", "'..' is not a valid name."),
    ] {
        cx.simulate_keystrokes("cmd-a backspace");
        cx.simulate_input(name);
        cx.simulate_keystrokes("enter");
        assert_eq!(explorer_rows(&explorer, cx)[3], format!("  ! {error}"));
    }
    assert!(folder.0.join("src/main.rs").is_file());

    // Enter renames; the open file's tab follows.
    cx.simulate_keystrokes("cmd-a backspace");
    cx.simulate_input("app.rs");
    cx.simulate_keystrokes("enter");
    assert_eq!(
        explorer_rows(&explorer, cx),
        ["src/", "  app.rs", "  lib.rs", "readme.md"]
    );
    assert!(folder.0.join("src/app.rs").is_file());
    assert!(!folder.0.join("src/main.rs").exists());
    assert_eq!(active_tab(&workspace, cx).0, "app.rs");
    assert!(is_open("src/app.rs", cx));

    // F2 in the tree; a directory is renamed whole and stays open, with the files in it.
    cx.simulate_keystrokes("up f2");
    assert_eq!(explorer_rows(&explorer, cx)[0], "[src]");
    cx.simulate_input("core");
    cx.simulate_keystrokes("enter");
    assert_eq!(
        explorer_rows(&explorer, cx),
        ["core/", "  app.rs", "  lib.rs", "readme.md"]
    );
    assert!(is_open("core/app.rs", cx));
    assert!(!is_open("src/app.rs", cx));
    assert_eq!(active_tab(&workspace, cx).0, "app.rs");

    // Escape, or Enter on the same name, changes nothing.
    cx.simulate_keystrokes("f2");
    cx.simulate_input("gone");
    cx.simulate_keystrokes("escape");
    cx.simulate_keystrokes("f2 enter");
    assert_eq!(
        explorer_rows(&explorer, cx),
        ["core/", "  app.rs", "  lib.rs", "readme.md"]
    );
    assert!(folder.0.join("core/lib.rs").is_file());
}

/// Drags the Explorer's row `from` and drops it on its row `to`, or at `to` if it is a point.
fn drag_explorer_row(from: usize, to: gpui::Point<Pixels>, cx: &mut gpui::VisualTestContext) {
    let start = explorer_row(from);
    cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_move(
        start + point(px(10.0), px(0.0)),
        MouseButton::Left,
        Modifiers::default(),
    );
    cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::default());
    cx.run_until_parked();
}

#[gpui::test]
fn entries_are_moved_by_dragging_them_in_the_explorer(cx: &mut TestAppContext) {
    let folder = TestFolder::new(
        "explorer-move",
        &["docs/guide.md", "src/main.rs", "src/lib.rs", "notes.txt"],
    );
    let (workspace, cx) = open_workspace(cx);
    let explorer = explorer_of(&workspace, cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap()
    });
    let root = std::fs::canonicalize(&folder.0).unwrap();
    let is_open = |path: &str, cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, _| {
            workspace.line_ending_of(root.join(path)).is_some()
        })
    };
    // Open `src` and `notes.txt`.
    cx.simulate_click(explorer_row(1), Modifiers::default());
    cx.simulate_click(explorer_row(4), Modifiers::default());
    assert_eq!(
        explorer_rows(&explorer, cx),
        ["docs/", "src/", "  lib.rs", "  main.rs", "notes.txt"]
    );
    assert_eq!(active_tab(&workspace, cx).0, "notes.txt");

    // A file onto a directory: it moves in, the directory opens, the tab follows.
    drag_explorer_row(4, explorer_row(0), cx);
    assert!(folder.0.join("docs/notes.txt").is_file());
    assert!(!folder.0.join("notes.txt").exists());
    assert_eq!(
        explorer_rows(&explorer, cx),
        [
            "docs/",
            "  guide.md",
            "  notes.txt",
            "src/",
            "  lib.rs",
            "  main.rs"
        ]
    );
    assert_eq!(
        explorer.read_with(cx, |e, cx| e.selected_label(cx)),
        Some("notes.txt".into())
    );
    assert!(is_open("docs/notes.txt", cx));
    assert_eq!(active_tab(&workspace, cx).0, "notes.txt");

    // A directory onto a file of another: into the file's directory, still open.
    drag_explorer_row(3, explorer_row(1), cx);
    assert_eq!(
        explorer_rows(&explorer, cx),
        [
            "docs/",
            "  src/",
            "    lib.rs",
            "    main.rs",
            "  guide.md",
            "  notes.txt"
        ]
    );
    assert!(folder.0.join("docs/src/main.rs").is_file());

    // Into itself, or one inside it, is refused with an alert, and nothing moves.
    drag_explorer_row(1, explorer_row(2), cx);
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("Ok");
    cx.run_until_parked();
    assert!(folder.0.join("docs/src/main.rs").is_file());

    // A clash too.
    std::fs::write(folder.0.join("guide.md"), "").unwrap();
    workspace.update(cx, |workspace, cx| workspace.refresh_project(cx));
    drag_explorer_row(4, explorer_row(12), cx);
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("Ok");
    cx.run_until_parked();
    assert!(folder.0.join("docs/guide.md").is_file());

    // Below the last row: to the root. The tab of a file inside follows its directory.
    cx.simulate_click(explorer_row(2), Modifiers::default());
    assert_eq!(active_tab(&workspace, cx).0, "lib.rs");
    drag_explorer_row(1, explorer_row(12), cx);
    assert_eq!(
        explorer_rows(&explorer, cx),
        [
            "docs/",
            "  guide.md",
            "  notes.txt",
            "src/",
            "  lib.rs",
            "  main.rs",
            "guide.md"
        ]
    );
    assert_eq!(active_tab(&workspace, cx).0, "lib.rs");
    assert!(is_open("src/lib.rs", cx));
    assert!(!is_open("docs/src/lib.rs", cx));
    std::fs::remove_dir_all(&folder.0).unwrap();
}

/// Right-clicks at `position` in the window.
fn right_click(position: gpui::Point<Pixels>, cx: &mut gpui::VisualTestContext) {
    cx.simulate_mouse_down(position, MouseButton::Right, Modifiers::default());
    cx.simulate_mouse_up(position, MouseButton::Right, Modifiers::default());
    cx.run_until_parked();
}

#[gpui::test]
fn the_explorer_context_menu_acts_on_the_entry_right_clicked(cx: &mut TestAppContext) {
    let folder = TestFolder::new("explorer-menu", &["src/main.rs", "readme.md"]);
    let (workspace, cx) = open_workspace(cx);
    let explorer = explorer_of(&workspace, cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap()
    });
    let menu = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        explorer.read_with(cx, |explorer, cx| explorer.context_menu_labels(cx))
    };
    let entry_items = [
        "New File...",
        "New Folder...",
        "Rename...",
        "Delete",
        "Show Excluded Files",
    ]
    .map(String::from);

    // On an entry: it is selected, and the menu has what applies to it. Escape closes it.
    right_click(explorer_row(1), cx);
    assert_eq!(menu(cx), Some(entry_items.to_vec()));
    assert_eq!(
        explorer.read_with(cx, |e, cx| e.selected_label(cx)),
        Some("readme.md".into())
    );
    cx.simulate_keystrokes("escape");
    assert_eq!(menu(cx), None);

    // Chosen with the keys: Rename acts on the entry right-clicked.
    right_click(explorer_row(0), cx);
    cx.simulate_keystrokes("down down down enter");
    assert_eq!(menu(cx), None);
    assert_eq!(explorer_rows(&explorer, cx)[0], "[src]");
    cx.simulate_keystrokes("escape");

    // Delete asks first, as from its key.
    right_click(explorer_row(1), cx);
    cx.simulate_keystrokes("up up enter");
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert!(folder.0.join("readme.md").is_file());

    // On empty space: only what applies to the root. A click outside closes it.
    let empty = explorer_row(8);
    right_click(empty, cx);
    let root_items = [&entry_items[..2], &entry_items[4..]].concat();
    assert_eq!(menu(cx), Some(root_items));
    cx.simulate_click(point(px(700.0), px(300.0)), Modifiers::default());
    assert_eq!(menu(cx), None);

    // Chosen with a click: New File goes in the root.
    right_click(empty, cx);
    cx.simulate_click(empty + point(px(30.0), px(14.0)), Modifiers::default());
    assert_eq!(menu(cx), None);
    assert_eq!(explorer_rows(&explorer, cx), ["[]", "src/", "readme.md"]);
    cx.simulate_input("todo.txt");
    cx.simulate_keystrokes("enter");
    assert!(folder.0.join("todo.txt").is_file());
    std::fs::remove_dir_all(&folder.0).unwrap();
}

#[gpui::test]
fn the_explorer_hides_what_files_exclude_names_unless_asked_to_show_it_dimmed(
    cx: &mut TestAppContext,
) {
    let files = ["src/main.rs", "dist/app.js", "build.log", "settings.toml"];
    let folder = TestFolder::new("explorer-excludes", &files);
    let settings = folder.0.join("settings.toml");
    let write = |text: &str| std::fs::write(&settings, text).unwrap();
    write("files.exclude = ['dist/', '*.log']\n");
    cx.update(|cx| {
        let mut registry = xm_settings::SettingsRegistry::default();
        register_exclude_settings(&mut registry).unwrap();
        init_settings(registry, Some(settings.clone()), cx);
    });
    let (workspace, cx) = open_workspace(cx);
    let explorer = explorer_of(&workspace, cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap()
    });
    assert_eq!(explorer_rows(&explorer, cx), ["src/", "settings.toml"]);

    // Shown, dimmed; and the menu says how to hide them again.
    cx.dispatch_action(ToggleExcludedFiles);
    let all = [
        "dist/ (excluded)",
        "src/",
        "build.log (excluded)",
        "settings.toml",
    ];
    assert_eq!(explorer_rows(&explorer, cx), all);
    says_what_it_does("explorer-dimmed-0", "Hidden by files.exclude", cx);
    right_click(explorer_row(8), cx);
    let menu = explorer.read_with(cx, |explorer, cx| explorer.context_menu_labels(cx));
    assert_eq!(
        menu.unwrap().last().map(String::as_str),
        Some("Hide Excluded Files")
    );
    cx.simulate_keystrokes("escape");
    cx.dispatch_action(ToggleExcludedFiles);
    assert_eq!(explorer_rows(&explorer, cx), ["src/", "settings.toml"]);

    // The setting changes: the Explorer follows.
    write("files.exclude = ['src']\n");
    cx.executor().advance_clock(xm_settings::READ_INTERVAL);
    let rest = ["dist/", "build.log", "settings.toml"];
    assert_eq!(explorer_rows(&explorer, cx), rest);
}

#[gpui::test]
fn the_explorer_shows_files_under_the_file_the_settings_nest_them_in(cx: &mut TestAppContext) {
    let files = [
        "lib/other.g.dart",
        "lib/service.dart",
        "lib/service.g.dart",
        "lib/service.part.dart",
        "lib/util.dart",
        "settings.toml",
    ];
    let folder = TestFolder::new("explorer-nesting", &files);
    let settings = folder.0.join("settings.toml");
    let write = |enabled: bool, exclude: &str, cx: &mut gpui::VisualTestContext| {
        let patterns = r#"{ "*.dart" = ["${capture}.g.dart", "${capture}.part.dart"] }"#;
        let text = format!(
            "files.exclude = [{exclude}]\n[explorer.file_nesting]\nenabled = {enabled}\n\
             patterns = {patterns}\n"
        );
        std::fs::write(&settings, text).unwrap();
        cx.executor().advance_clock(xm_settings::READ_INTERVAL);
    };
    cx.update(|cx| {
        let mut registry = xm_settings::SettingsRegistry::default();
        register_exclude_settings(&mut registry).unwrap();
        crate::register_file_nesting_settings(&mut registry).unwrap();
        init_settings(registry, Some(settings.clone()), cx);
    });
    let (workspace, cx) = open_workspace(cx);
    let explorer = explorer_of(&workspace, cx);
    write(true, "", cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap()
    });
    let click_row = |index, cx: &mut gpui::VisualTestContext| {
        cx.simulate_click(explorer_row(index), Modifiers::default());
    };
    let selected = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        explorer.read_with(cx, |explorer, cx| explorer.selected_label(cx))
    };

    // Closed at first; a file with none to go under is where it was.
    click_row(0, cx);
    let closed = [
        "lib/",
        "  other.g.dart",
        "  service.dart",
        "  util.dart",
        "settings.toml",
    ];
    assert_eq!(explorer_rows(&explorer, cx), closed);
    // A click opens the file, and shows what is under it; another hides it.
    click_row(2, cx);
    let open = [
        "lib/",
        "  other.g.dart",
        "  service.dart",
        "    service.g.dart",
        "    service.part.dart",
        "  util.dart",
        "settings.toml",
    ];
    assert_eq!(explorer_rows(&explorer, cx), open);
    assert_eq!(active_tab(&workspace, cx).0, "service.dart");
    click_row(2, cx);
    assert_eq!(explorer_rows(&explorer, cx), closed);
    // With the keys, like a directory.
    explorer.update_in(cx, |explorer, window, _| explorer.focus_tree(window));
    cx.simulate_keystrokes("right");
    assert_eq!(explorer_rows(&explorer, cx), open);
    cx.simulate_keystrokes("down");
    assert_eq!(selected(cx).as_deref(), Some("service.g.dart"));

    // Renamed to what goes under nothing, and back while its parent is closed: it opens.
    let rename = |name: &str, cx: &mut gpui::VisualTestContext| {
        cx.dispatch_action(RenameEntry);
        cx.run_until_parked();
        cx.simulate_keystrokes("cmd-a backspace");
        cx.simulate_input(name);
        cx.simulate_keystrokes("enter");
    };
    rename("service.x.dart", cx);
    let renamed = [
        "lib/",
        "  other.g.dart",
        "  service.dart",
        "    service.part.dart",
        "  service.x.dart",
        "  util.dart",
        "settings.toml",
    ];
    assert_eq!(explorer_rows(&explorer, cx), renamed);
    assert_eq!(selected(cx).as_deref(), Some("service.x.dart"));
    cx.simulate_keystrokes("up up left down");
    assert_eq!(selected(cx).as_deref(), Some("service.x.dart"));
    rename("service.g.dart", cx);
    assert_eq!(explorer_rows(&explorer, cx), open);
    assert_eq!(selected(cx).as_deref(), Some("service.g.dart"));

    // A hidden file stays hidden under its parent, and the files of a hidden parent show.
    write(true, "'*.g.dart'", cx);
    assert_eq!(
        explorer_rows(&explorer, cx),
        [
            "lib/",
            "  service.dart",
            "    service.part.dart",
            "  util.dart",
            "settings.toml"
        ]
    );
    write(true, "'service.dart'", cx);
    let flat = [
        "lib/",
        "  other.g.dart",
        "  service.g.dart",
        "  service.part.dart",
        "  util.dart",
        "settings.toml",
    ];
    assert_eq!(explorer_rows(&explorer, cx), flat);
    cx.dispatch_action(ToggleExcludedFiles);
    let dimmed = explorer_rows(&explorer, cx);
    assert_eq!(
        dimmed[2..4],
        ["  service.dart (excluded)", "    service.g.dart"]
    );
    cx.dispatch_action(ToggleExcludedFiles);

    // Off: every file where it is.
    write(false, "", cx);
    let mut all = flat.to_vec();
    all.insert(2, "  service.dart");
    assert_eq!(explorer_rows(&explorer, cx), all);
}

#[gpui::test]
fn the_file_of_the_active_tab_is_revealed_in_the_explorer(cx: &mut TestAppContext) {
    let many: Vec<String> = (0..60).map(|at| format!("many/f{at:02}.txt")).collect();
    let mut files = vec![
        "src/deep/file.rs",
        "lib/service.dart",
        "lib/service.g.dart",
        "dist/app.js",
        "settings.toml",
    ];
    files.extend(many.iter().map(String::as_str));
    let folder = TestFolder::new("explorer-reveal", &files);
    let other = TestFolder::new("explorer-reveal-other", &["out.txt"]);
    let root = folder.0.canonicalize().unwrap();
    let settings = root.join("settings.toml");
    let text = "files.exclude = ['dist/']\n[explorer.file_nesting]\nenabled = true\n\
                patterns = { \"*.dart\" = [\"${capture}.g.dart\"] }\n";
    std::fs::write(&settings, text).unwrap();
    cx.update(|cx| {
        let mut registry = xm_settings::SettingsRegistry::default();
        register_exclude_settings(&mut registry).unwrap();
        crate::register_file_nesting_settings(&mut registry).unwrap();
        init_settings(registry, Some(settings.clone()), cx);
    });
    let (workspace, cx) = open_workspace(cx);
    let explorer = explorer_of(&workspace, cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&root, window, cx).unwrap()
    });
    let top = ["lib/", "many/", "src/", "settings.toml"];
    assert_eq!(explorer_rows(&explorer, cx), top);
    // Opens a file and reveals it; gives what is selected in the tree.
    let reveal = |path: std::path::PathBuf, cx: &mut gpui::VisualTestContext| {
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_file(path, window, cx);
            workspace.select_panel(&"search".into(), cx);
        });
        cx.dispatch_action(crate::RevealActiveFile);
        cx.run_until_parked();
        explorer.read_with(cx, |explorer, cx| explorer.selected_label(cx))
    };

    // The folders above it are read and opened, the Explorer comes back and has the keys.
    assert_eq!(
        reveal(root.join("src/deep/file.rs"), cx).as_deref(),
        Some("file.rs")
    );
    let deep = [
        "lib/",
        "many/",
        "src/",
        "  deep/",
        "    file.rs",
        "settings.toml",
    ];
    assert_eq!(explorer_rows(&explorer, cx), deep);
    let shown = workspace.read_with(cx, |it, _| it.is_panel_on_screen(&"explorer".into()));
    assert!(shown);
    assert!(explorer.update_in(cx, |explorer, window, _| explorer.is_tree_focused(window)));

    // Under another file: that one is opened too.
    assert_eq!(
        reveal(root.join("lib/service.g.dart"), cx).as_deref(),
        Some("service.g.dart")
    );
    assert_eq!(
        explorer_rows(&explorer, cx)[..3],
        ["lib/", "  service.dart", "    service.g.dart"]
    );

    // Hidden by files.exclude, or not in the folder: nothing changes, also not the panel.
    let before = explorer_rows(&explorer, cx);
    for path in [root.join("dist/app.js"), other.0.join("out.txt")] {
        assert_eq!(reveal(path, cx).as_deref(), Some("service.g.dart"));
        assert_eq!(explorer_rows(&explorer, cx), before);
        let shown = workspace.read_with(cx, |it, _| it.is_panel_on_screen(&"explorer".into()));
        assert!(!shown);
    }
    // Shown dimmed, it is revealed like any other.
    cx.dispatch_action(ToggleExcludedFiles);
    assert_eq!(
        reveal(root.join("dist/app.js"), cx).as_deref(),
        Some("app.js (excluded)")
    );
    cx.dispatch_action(ToggleExcludedFiles);

    // Far down a long folder: the tree scrolls to it.
    assert_eq!(
        explorer.read_with(cx, |explorer, _| explorer.scrolled()),
        0.0
    );
    assert_eq!(
        reveal(root.join("many/f55.txt"), cx).as_deref(),
        Some("f55.txt")
    );
    assert!(explorer.read_with(cx, |explorer, _| explorer.scrolled()) > 0.0);
}

#[gpui::test]
fn what_an_active_plugin_leaves_out_is_left_out_unless_the_user_brings_it_back(
    cx: &mut TestAppContext,
) {
    let files = [
        "__pycache__/main.pyc",
        ".venv/python",
        "main.py",
        "settings.toml",
    ];
    let folder = TestFolder::new("explorer-plugin-excludes", &files);
    let settings = folder.0.join("settings.toml");
    std::fs::write(&settings, "files.exclude = ['!.venv/']\n").unwrap();
    cx.update(|cx| {
        let mut registry = xm_settings::SettingsRegistry::default();
        register_exclude_settings(&mut registry).unwrap();
        init_settings(registry, Some(settings.clone()), cx);
    });
    let (workspace, cx) = open_workspace(cx);
    let explorer = explorer_of(&workspace, cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap()
    });
    let everything = [".venv/", "__pycache__/", "main.py", "settings.toml"];
    assert_eq!(explorer_rows(&explorer, cx), everything);

    // The plugin comes: what it names goes, but for what the user's settings bring back.
    cx.update(|_, cx| {
        let left_out = vec!["__pycache__/".into(), ".venv/".into()];
        PluginExcludes::register("acme.python", left_out, Vec::new(), cx);
    });
    assert_eq!(
        explorer_rows(&explorer, cx),
        [".venv/", "main.py", "settings.toml"]
    );
    let excludes = workspace.read_with(cx, |workspace, cx| workspace.file_excludes(cx));
    assert_eq!(excludes, ["__pycache__/", ".venv/", "!.venv/"]);

    // It goes: all is shown again.
    cx.update(|_, cx| PluginExcludes::unregister("acme.python", cx));
    assert_eq!(explorer_rows(&explorer, cx), everything);
}

#[gpui::test]
fn deleting_in_the_explorer_asks_then_closes_the_tabs_of_what_went(cx: &mut TestAppContext) {
    let folder = TestFolder::new(
        "explorer-delete",
        &["src/main.rs", "src/lib.rs", "notes.txt", "readme.md"],
    );
    let (workspace, cx) = open_workspace(cx);
    let explorer = explorer_of(&workspace, cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap()
    });
    let click_row = |index, cx: &mut gpui::VisualTestContext| {
        cx.simulate_click(explorer_row(index), Modifiers::default());
    };
    // (title, deleted, modified) of each tab
    let tabs = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        workspace.read_with(cx, |workspace, cx| {
            let pane = workspace.area.pane.read(cx);
            (0..pane.tab_count())
                .map(|index| {
                    let title = pane.title(index).unwrap().to_string();
                    (
                        title,
                        pane.is_tab_deleted(index),
                        pane.is_tab_modified(index),
                    )
                })
                .collect::<Vec<_>>()
        })
    };
    let tab = |title: &str, deleted, modified| (title.to_string(), deleted, modified);
    click_row(0, cx);
    click_row(1, cx);
    click_row(3, cx);
    cx.simulate_input("!");
    assert_eq!(
        explorer_rows(&explorer, cx),
        ["src/", "  lib.rs", "  main.rs", "notes.txt", "readme.md"]
    );

    // Cmd+Backspace in the tree asks first; Cancel leaves it be.
    click_row(0, cx);
    click_row(0, cx);
    cx.simulate_keystrokes("cmd-backspace");
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert!(folder.0.join("src").is_dir());

    // A directory goes with what is in it, and the tabs of its files close.
    cx.simulate_keystrokes("cmd-backspace");
    cx.simulate_prompt_answer("Move to Trash");
    cx.run_until_parked();
    assert!(!folder.0.join("src").exists());
    assert_eq!(explorer_rows(&explorer, cx), ["notes.txt", "readme.md"]);
    assert_eq!(
        tabs(cx),
        [
            tab("Untitled-1", false, false),
            tab("notes.txt", false, true)
        ]
    );

    // A file with unsaved edits keeps its tab, marked deleted, until it is saved again.
    click_row(0, cx);
    cx.dispatch_action(DeleteEntry);
    cx.simulate_prompt_answer("Move to Trash");
    cx.run_until_parked();
    assert!(!folder.0.join("notes.txt").exists());
    assert_eq!(explorer_rows(&explorer, cx), ["readme.md"]);
    assert_eq!(
        tabs(cx),
        [
            tab("Untitled-1", false, false),
            tab("notes.txt", true, true)
        ]
    );
    cx.simulate_keystrokes("cmd-s");
    assert_eq!(
        std::fs::read_to_string(folder.0.join("notes.txt")).unwrap(),
        "!"
    );
    assert_eq!(
        tabs(cx),
        [
            tab("Untitled-1", false, false),
            tab("notes.txt", false, false)
        ]
    );
}

/// (title of the active tab, whether it shows as modified)
fn active_tab(workspace: &Entity<Workspace>, cx: &mut gpui::VisualTestContext) -> (String, bool) {
    workspace.read_with(cx, |workspace, cx| {
        let pane = workspace.area.pane.read(cx);
        let index = pane.active_index().unwrap();
        (
            pane.active_title().unwrap().to_string(),
            pane.is_tab_modified(index),
        )
    })
}

#[gpui::test]
fn go_to_line_moves_the_cursor_and_shows_it(cx: &mut TestAppContext) {
    let folder = TestFolder::new("go-to-line", &["long.txt"]);
    let path = std::fs::canonicalize(&folder.0).unwrap().join("long.txt");
    std::fs::write(&path, "a line\n".repeat(499) + "ñandú").unwrap();
    let (workspace, cx) = open_workspace(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_file(&path, window, cx)
    });
    cx.run_until_parked();
    // Where the cursor is, which has to be in view.
    let position = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        workspace.read_with(cx, |workspace, cx| {
            let editor = workspace.active_editor(cx).unwrap().read(cx);
            let head = editor.selection().head();
            let line = editor.buffer().offset_to_point(head).unwrap().line;
            assert!(editor.visible_lines().contains(&line), "line {line}");
            workspace.position_status(cx).unwrap().to_string()
        })
    };
    // What the popup says: its row, or what is there without one.
    let says = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, cx| {
            let (popup, _) = workspace.command_palette.as_ref()?;
            let popup = popup.read(cx);
            let row = popup.rows().next();
            Some(row.unwrap_or(popup.nothing_matches()).to_string())
        })
    };
    cx.simulate_keystrokes("ctrl-g");
    assert_eq!(
        says(cx).as_deref(),
        Some("A line from 1 to 500, or line:column")
    );
    cx.simulate_input("300");
    assert_eq!(says(cx).as_deref(), Some("Go to line 300"));
    cx.simulate_keystrokes("enter");
    assert_eq!((says(cx), position(cx).as_str()), (None, "300:1"));
    // The keyboard is back in the text, and the place left can be gone back to.
    cx.simulate_keystrokes("right");
    assert_eq!(position(cx), "300:2");
    cx.simulate_keystrokes("ctrl--");
    assert_eq!(position(cx), "1:1");

    // From the status bar, to a column; a line that is not there is the last.
    let place = cx.debug_bounds("cursor-position").unwrap().center();
    cx.simulate_click(place, gpui::Modifiers::none());
    cx.simulate_input("900:3");
    assert_eq!(says(cx).as_deref(), Some("Go to line 500, column 3"));
    cx.simulate_keystrokes("enter");
    assert_eq!(position(cx), "500:3");

    // What is no place goes nowhere, nor does giving up.
    cx.simulate_keystrokes("ctrl-g");
    cx.simulate_input("x");
    cx.simulate_keystrokes("enter");
    assert!(says(cx).is_some());
    cx.simulate_keystrokes("escape");
    assert_eq!((says(cx), position(cx).as_str()), (None, "500:3"));

    // From the palette, and only with a text to go to a line of.
    cx.simulate_keystrokes("cmd-shift-p");
    cx.simulate_input("Go to Line");
    cx.simulate_keystrokes("enter");
    cx.simulate_input("2");
    cx.simulate_keystrokes("enter");
    assert_eq!(position(cx), "2:1");
    // The untitled tab goes too.
    cx.simulate_keystrokes("cmd-w cmd-w");
    assert!(workspace.read_with(cx, |it, cx| it.active_editor(cx).is_none()));
    cx.simulate_keystrokes("ctrl-g");
    assert_eq!(says(cx), None);
}

#[gpui::test]
fn the_status_bar_follows_the_cursor_of_the_active_editor(cx: &mut TestAppContext) {
    let folder = TestFolder::new("position", &["notes.txt", "other.txt", "image.bin"]);
    let path = |name: &str| std::fs::canonicalize(&folder.0).unwrap().join(name);
    std::fs::write(path("notes.txt"), "one\ntwo\nthree\n").unwrap();
    std::fs::write(path("image.bin"), [0, 159, 146, 150]).unwrap();
    let (workspace, cx) = open_workspace(cx);
    let open = |name: &str, cx: &mut gpui::VisualTestContext| {
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_file(path(name), window, cx)
        });
        cx.run_until_parked();
    };
    // What it says, and how wide it is drawn.
    let shown = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        let text = workspace.read_with(cx, |workspace, cx| workspace.position_status(cx))?;
        let drawn = cx.debug_bounds("cursor-position").unwrap();
        Some((text.to_string(), drawn.size.width))
    };

    open("notes.txt", cx);
    let (text, short) = shown(cx).unwrap();
    assert_eq!(text, "1:1");
    cx.simulate_keystrokes("down right right");
    assert_eq!(shown(cx).unwrap().0, "2:3");
    // What is drawn changes with it.
    cx.simulate_keystrokes("shift-down");
    let (text, long) = shown(cx).unwrap();
    assert_eq!(text, "3:3 (4 chars, 2 lines)");
    assert!(long > short);

    // Another tab has its own cursor, and one that is not an editor has none.
    open("other.txt", cx);
    assert_eq!(shown(cx).unwrap().0, "1:1");
    open("image.bin", cx);
    assert_eq!(shown(cx), None);
    open("notes.txt", cx);
    assert_eq!(shown(cx).unwrap().0, "3:3 (4 chars, 2 lines)");
    // The other half of a split has a cursor of its own.
    cx.simulate_keystrokes("cmd-\\");
    cx.simulate_keystrokes("cmd-up");
    assert_eq!(shown(cx).unwrap().0, "1:1");
    cx.simulate_keystrokes("cmd-k cmd-left");
    assert_eq!(shown(cx).unwrap().0, "3:3 (4 chars, 2 lines)");
    // No tab, nothing.
    cx.simulate_keystrokes("cmd-w cmd-w cmd-w cmd-w cmd-w cmd-w");
    assert_eq!(shown(cx), None);
}

#[gpui::test]
fn the_status_bar_tells_the_line_separator_and_encoding(cx: &mut TestAppContext) {
    let folder = TestFolder::new("encoding", &["unix.txt", "windows.txt", "image.bin"]);
    let path = |name: &str| std::fs::canonicalize(&folder.0).unwrap().join(name);
    std::fs::write(path("unix.txt"), "one\ntwo\n").unwrap();
    std::fs::write(path("windows.txt"), "\u{feff}one\r\ntwo\r\n").unwrap();
    std::fs::write(path("image.bin"), [0, 159, 146, 150]).unwrap();
    let (workspace, cx) = open_workspace(cx);
    let shown = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        workspace.read_with(cx, |workspace, cx| {
            let ending = workspace.line_ending_status(cx)?;
            Some((
                ending.to_string(),
                workspace.encoding_status(cx)?.to_string(),
            ))
        })
    };
    let facts = |ending: &str, encoding: &str| Some((ending.to_owned(), encoding.to_owned()));
    let open = |name: &str, cx: &mut gpui::VisualTestContext| {
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_file(path(name), window, cx)
        });
        shown(cx)
    };

    // A new text is saved with the defaults.
    cx.simulate_keystrokes("cmd-n");
    assert_eq!(shown(cx), facts("LF", "UTF-8"));
    assert_eq!(open("unix.txt", cx), facts("LF", "UTF-8"));
    assert_eq!(open("image.bin", cx), None);
    assert_eq!(open("windows.txt", cx), facts("CRLF", "UTF-8 with BOM"));

    // The mark is not of the text: one step to the right is after the `o`.
    cx.simulate_keystrokes("right");
    let position = workspace.read_with(cx, |workspace, cx| workspace.position_status(cx));
    assert_eq!(position, Some("1:2".into()));
    let text = workspace.read_with(cx, |workspace, cx| {
        let view = workspace
            .area
            .pane
            .read(cx)
            .active_view()
            .unwrap()
            .entity_id();
        workspace
            .editor_of(view, cx)
            .unwrap()
            .read(cx)
            .buffer()
            .text()
    });
    assert_eq!(text, "one\r\ntwo\r\n");

    // Both are kept when the file is saved, and the other half of a split says the same.
    cx.simulate_keystrokes("cmd-down");
    cx.simulate_input("three");
    cx.simulate_keystrokes("enter cmd-s");
    cx.run_until_parked();
    let saved = std::fs::read_to_string(path("windows.txt")).unwrap();
    assert_eq!(saved, "\u{feff}one\r\ntwo\r\nthree\r\n");
    cx.simulate_keystrokes("cmd-\\");
    assert_eq!(shown(cx), facts("CRLF", "UTF-8 with BOM"));

    // Another program writes it without: it is read again, and saved without.
    std::fs::write(path("windows.txt"), "one\n").unwrap();
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.check_open_files(window, cx)
    });
    assert_eq!(shown(cx), facts("LF", "UTF-8"));
}

#[gpui::test]
fn the_status_bar_tells_the_indentation(cx: &mut TestAppContext) {
    let folder = TestFolder::new("indentation", &["two.txt", "tabs.txt", "image.bin"]);
    let path = |name: &str| std::fs::canonicalize(&folder.0).unwrap().join(name);
    std::fs::write(path("two.txt"), "a\n  b\n").unwrap();
    std::fs::write(path("tabs.txt"), "a\n\tb\n").unwrap();
    std::fs::write(path("image.bin"), [0, 159, 146, 150]).unwrap();
    let (workspace, cx) = open_workspace(cx);
    let shown = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        let text = workspace.read_with(cx, |workspace, cx| workspace.indentation_status(cx));
        text.map(|text| text.to_string())
    };
    let open = |name: &str, cx: &mut gpui::VisualTestContext| {
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_file(path(name), window, cx)
        });
        shown(cx)
    };

    assert_eq!(open("two.txt", cx).as_deref(), Some("2 spaces"));
    assert_eq!(open("tabs.txt", cx).as_deref(), Some("Tab"));
    assert_eq!(open("image.bin", cx), None);
    // A new text has the default until it tells, and goes on being read as it changes.
    cx.simulate_keystrokes("cmd-n");
    assert_eq!(shown(cx).as_deref(), Some("Tab"));
    cx.simulate_input("a");
    cx.simulate_keystrokes("enter");
    cx.simulate_input("    b");
    assert_eq!(shown(cx).as_deref(), Some("4 spaces"));
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(shown(cx).as_deref(), Some("Tab"));
}

#[gpui::test]
fn saving_writes_the_file_and_clears_the_modified_marker(cx: &mut TestAppContext) {
    let folder = TestFolder::new("save", &["notes.txt"]);
    let path = std::fs::canonicalize(&folder.0).unwrap().join("notes.txt");
    std::fs::write(&path, "one\r\ntwo\r\n").unwrap();
    let (workspace, cx) = open_workspace(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_file(&path, window, cx)
    });

    // A line typed into a file with Windows line endings is saved with one too.
    cx.simulate_keystrokes("cmd-down");
    cx.simulate_input("three");
    cx.simulate_keystrokes("enter");
    assert_eq!(active_tab(&workspace, cx), ("notes.txt".into(), true));
    cx.simulate_keystrokes("cmd-s");
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "one\r\ntwo\r\nthree\r\n"
    );
    assert_eq!(active_tab(&workspace, cx), ("notes.txt".into(), false));
    assert!(!cx.has_pending_prompt());

    // The file cannot be written (its folder is gone): the user is told, and the tab keeps
    // its marker.
    cx.simulate_input("four");
    std::fs::remove_dir_all(&folder.0).unwrap();
    cx.simulate_keystrokes("cmd-s");
    let (message, detail) = cx.pending_prompt().unwrap();
    assert_eq!(message, "Could not save notes.txt");
    assert!(!detail.is_empty());
    cx.simulate_prompt_answer("Ok");
    assert_eq!(active_tab(&workspace, cx), ("notes.txt".into(), true));
}

#[gpui::test]
fn saving_an_untitled_tab_asks_where(cx: &mut TestAppContext) {
    let folder = TestFolder::new("save-as", &["existing.txt"]);
    let root = std::fs::canonicalize(&folder.0).unwrap();
    let (workspace, cx) = open_workspace(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&root, window, cx).unwrap()
    });
    cx.simulate_input("hello");
    assert_eq!(active_tab(&workspace, cx), ("Untitled-1".into(), true));

    // Cancelling the dialog changes nothing.
    cx.simulate_keystrokes("cmd-s");
    cx.simulate_new_path_selection(|_| None);
    cx.run_until_parked();
    assert_eq!(active_tab(&workspace, cx), ("Untitled-1".into(), true));

    // The dialog starts in the project's folder; the tab takes the name chosen there.
    cx.simulate_keystrokes("cmd-s");
    let path = root.join("hello.txt");
    cx.simulate_new_path_selection(|directory| {
        assert_eq!(directory, root);
        Some(path.clone())
    });
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "hello");
    assert_eq!(active_tab(&workspace, cx), ("hello.txt".into(), false));

    // From now on it is a file like any other: saved without asking, found when opened.
    cx.simulate_input("!");
    cx.simulate_keystrokes("cmd-s");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "hello!");
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_file(&path, window, cx)
    });
    assert_eq!(
        workspace.read_with(cx, |workspace, cx| workspace.area.pane.read(cx).tab_count()),
        1
    );
}

#[gpui::test]
fn save_as_writes_another_file_and_the_tabs_go_on_with_it(cx: &mut TestAppContext) {
    let folder = TestFolder::new("save-as-other", &["a.txt", "in/b.txt", "c.txt"]);
    let root = std::fs::canonicalize(&folder.0).unwrap();
    let read = |name: &str| std::fs::read_to_string(root.join(name)).unwrap();
    std::fs::write(root.join("in/b.txt"), "old\r\n").unwrap();
    let (workspace, cx) = open_new_window(cx);
    let open = |name: &str, cx: &mut gpui::VisualTestContext| {
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_file(root.join(name), window, cx)
        });
    };
    let save_as = |name: Option<&str>, cx: &mut gpui::VisualTestContext| {
        cx.dispatch_action(SaveAs);
        cx.simulate_new_path_selection(|_| name.map(|name| root.join(name)));
        cx.run_until_parked();
    };

    // In both panes it is in, with its line endings; what was typed is not in the old file.
    open("in/b.txt", cx);
    cx.simulate_keystrokes("cmd-\\");
    cx.simulate_input("new ");
    save_as(None, cx);
    assert_eq!(panes_state(&workspace, cx), "b.txt | [b.txt]");
    assert_eq!(modified_marks(&workspace, cx), [true, true]);
    cx.dispatch_action(SaveAs);
    cx.simulate_new_path_selection(|directory| {
        assert_eq!(directory, root.join("in"), "from where the file is");
        Some(root.join("in/lib.rs"))
    });
    cx.run_until_parked();
    assert_eq!(panes_state(&workspace, cx), "lib.rs | [lib.rs]");
    assert_eq!(modified_marks(&workspace, cx), [false, false]);
    assert_eq!(
        (read("in/b.txt"), read("in/lib.rs")),
        ("old\r\n".into(), "new old\r\n".into())
    );
    cx.simulate_input("x");
    cx.simulate_keystrokes("cmd-s");
    assert_eq!(
        (read("in/b.txt"), read("in/lib.rs")),
        ("old\r\n".into(), "new xold\r\n".into())
    );
    let language = workspace.read_with(cx, |workspace, cx| {
        let view = workspace
            .area
            .pane
            .read(cx)
            .active_view()
            .unwrap()
            .entity_id();
        workspace
            .view_document(view, cx)
            .unwrap()
            .read(cx)
            .language()
            .cloned()
    });
    assert!(language.is_some_and(|language| language.to_string() == "rust"));
    // The old file opens as another.
    open("in/b.txt", cx);
    assert_eq!(panes_state(&workspace, cx), "lib.rs | [lib.rs,b.txt]");

    // Over itself it is a save. Over a file that is open, its tab gives way; not if that has
    // changes of its own.
    cx.simulate_input("1");
    save_as(Some("in/b.txt"), cx);
    assert_eq!(read("in/b.txt"), "1old\r\n");
    open("a.txt", cx);
    save_as(Some("in/b.txt"), cx);
    assert_eq!(panes_state(&workspace, cx), "lib.rs | [lib.rs,b.txt]");
    assert_eq!(read("in/b.txt"), "");
    cx.simulate_input("mine");
    open("c.txt", cx);
    cx.simulate_input("other");
    save_as(Some("in/b.txt"), cx);
    let (message, why) = cx.pending_prompt().unwrap();
    assert_eq!(message, "Could not save b.txt");
    assert!(why.contains("another tab"), "{why}");
    cx.simulate_prompt_answer("Ok");
    assert_eq!(panes_state(&workspace, cx), "lib.rs | [lib.rs,b.txt,c.txt]");
    assert_eq!((read("in/b.txt"), read("c.txt")), ("".into(), "".into()));
}

#[gpui::test]
fn save_all_saves_every_tab_and_asks_for_the_untitled(cx: &mut TestAppContext) {
    let folder = TestFolder::new("save-all", &["a.txt", "b.txt"]);
    let root = std::fs::canonicalize(&folder.0).unwrap();
    let read = |name: &str| std::fs::read_to_string(root.join(name)).unwrap_or_default();
    let (workspace, cx) = open_new_window(cx);
    let available = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        cx.update(|window, cx| window.is_action_available(&SaveAll, cx))
    };
    assert!(!available(cx));
    for text in ["one", "two"] {
        cx.simulate_keystrokes("cmd-n");
        cx.simulate_input(text);
    }
    for name in ["a.txt", "b.txt"] {
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_file(root.join(name), window, cx)
        });
        cx.simulate_input(name);
    }
    assert!(available(cx));

    // The files are written before anything is asked. Cancelled, the first stays unsaved.
    cx.dispatch_action(SaveAll);
    cx.run_until_parked();
    assert_eq!(
        (read("a.txt"), read("b.txt")),
        ("a.txt".into(), "b.txt".into())
    );
    cx.simulate_new_path_selection(|_| None);
    cx.run_until_parked();
    cx.simulate_new_path_selection(|_| Some(root.join("two.txt")));
    cx.run_until_parked();
    assert_eq!(read("two.txt"), "two");
    assert_eq!(
        panes_state(&workspace, cx),
        "[Untitled-1,two.txt,a.txt,b.txt]"
    );
    assert_eq!(modified_marks(&workspace, cx), [true, false, false, false]);

    cx.dispatch_action(SaveAll);
    cx.run_until_parked();
    cx.simulate_new_path_selection(|_| Some(root.join("one.txt")));
    cx.run_until_parked();
    assert_eq!(read("one.txt"), "one");
    assert!(!available(cx));
}

#[gpui::test]
fn closing_a_modified_tab_asks_first(cx: &mut TestAppContext) {
    let folder = TestFolder::new("close", &["notes.txt"]);
    let path = std::fs::canonicalize(&folder.0).unwrap().join("notes.txt");
    let (workspace, cx) = open_workspace(cx);
    let tab_count = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, cx| workspace.area.pane.read(cx).tab_count())
    };
    let answer = |button: &str, cx: &mut gpui::VisualTestContext| {
        let (message, _) = cx.pending_prompt().expect("closing should have asked");
        assert!(message.contains("save the changes"), "{message}");
        cx.simulate_prompt_answer(button);
        cx.run_until_parked();
    };

    // Nothing to lose: no question.
    cx.simulate_keystrokes("cmd-n cmd-w");
    assert!(!cx.has_pending_prompt());
    assert_eq!(tab_count(cx), 1);

    // Cancel keeps the tab and its changes.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_file(&path, window, cx)
    });
    cx.simulate_input("draft");
    cx.simulate_keystrokes("cmd-w");
    assert_eq!(tab_count(cx), 2);
    answer("Cancel", cx);
    assert_eq!(active_tab(&workspace, cx), ("notes.txt".into(), true));

    // Save writes the file, then closes.
    cx.simulate_keystrokes("cmd-w");
    answer("Save", cx);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "draft");
    assert_eq!(active_tab(&workspace, cx), ("Untitled-1".into(), false));

    // Don't Save closes without writing. The close button of a tab in the background asks
    // too, and shows which tab it is asking about.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_file(&path, window, cx)
    });
    cx.simulate_input("more ");
    cx.simulate_keystrokes("ctrl-tab");
    workspace.update(cx, |workspace, cx| {
        workspace.area.pane.update(cx, |pane, cx| {
            let notes = pane
                .index_of(pane.active_view().unwrap().entity_id())
                .unwrap()
                + 1;
            pane.activate_tab(notes);
            let view = pane.active_view().unwrap().entity_id();
            pane.activate_tab(0);
            cx.emit(PaneEvent::CloseRequested(view));
        })
    });
    cx.run_until_parked();
    assert_eq!(active_tab(&workspace, cx), ("notes.txt".into(), true));
    answer("Don't Save", cx);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "draft");
    assert_eq!(tab_count(cx), 1);
    assert_eq!(focused_tab(&workspace, cx), Some(0));

    // Save on a tab without a file asks where; giving up there keeps the tab open.
    cx.simulate_input("unsaved");
    cx.simulate_keystrokes("cmd-w");
    answer("Save", cx);
    cx.simulate_new_path_selection(|_| None);
    cx.run_until_parked();
    assert_eq!(active_tab(&workspace, cx), ("Untitled-1".into(), true));
    cx.simulate_keystrokes("cmd-w");
    answer("Save", cx);
    let new_path = path.with_file_name("new.txt");
    cx.simulate_new_path_selection(|_| Some(new_path.clone()));
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(&new_path).unwrap(), "unsaved");
    assert_eq!(tab_count(cx), 0);

    // A save that fails keeps the tab open as well.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_file(&path, window, cx)
    });
    cx.simulate_input("lost?");
    std::fs::remove_dir_all(&folder.0).unwrap();
    cx.simulate_keystrokes("cmd-w");
    answer("Save", cx);
    assert_eq!(cx.pending_prompt().unwrap().0, "Could not save notes.txt");
    cx.simulate_prompt_answer("Ok");
    cx.run_until_parked();
    assert_eq!(active_tab(&workspace, cx), ("notes.txt".into(), true));
}

#[gpui::test]
fn closing_the_window_or_quitting_asks_about_unsaved_changes(cx: &mut TestAppContext) {
    let folder = TestFolder::new("quit", &["a.txt", "b.txt", "c.txt"]);
    let root = std::fs::canonicalize(&folder.0).unwrap();
    let (workspace, cx) = open_workspace(cx);
    let window_count = |cx: &mut gpui::VisualTestContext| cx.windows().len();
    let titles = |cx: &mut gpui::VisualTestContext| -> Vec<String> {
        workspace.read_with(cx, |workspace, cx| {
            let pane = workspace.area.pane.read(cx);
            (0..pane.tab_count())
                .map(|index| pane.title(index).unwrap().to_string())
                .collect()
        })
    };
    let answer = |file: &str, button: &str, cx: &mut gpui::VisualTestContext| {
        let (message, _) = cx.pending_prompt().expect("there are unsaved changes");
        assert!(message.contains(file), "{message}");
        cx.simulate_prompt_answer(button);
        cx.run_until_parked();
    };
    // Two files with changes and, between them, one without.
    for (file, text) in [("a.txt", "one"), ("b.txt", "two")] {
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_file(root.join(file), window, cx);
            if file == "a.txt" {
                workspace.open_file(root.join("c.txt"), window, cx);
                workspace.open_file(root.join(file), window, cx);
            }
        });
        cx.simulate_input(text);
    }

    // Quitting asks about each in turn; Cancel on the second one stops there. What was
    // saved before stays saved, and no tab is closed.
    cx.update(|_, cx| quit(cx));
    cx.run_until_parked();
    answer("a.txt", "Save", cx);
    answer("b.txt", "Cancel", cx);
    assert!(!cx.has_pending_prompt());
    assert_eq!(std::fs::read_to_string(root.join("a.txt")).unwrap(), "one");
    assert_eq!(titles(cx), ["Untitled-1", "a.txt", "c.txt", "b.txt"]);

    // The same for the window: it stays open while there is something to ask...
    assert!(!cx.simulate_close());
    cx.run_until_parked();
    answer("b.txt", "Cancel", cx);
    assert_eq!(window_count(cx), 1);
    // ...and closes by itself once the last change is dealt with.
    assert!(!cx.simulate_close());
    cx.run_until_parked();
    answer("b.txt", "Don't Save", cx);
    assert_eq!(std::fs::read_to_string(root.join("b.txt")).unwrap(), "");
    assert_eq!(window_count(cx), 0);
}

#[gpui::test]
fn closing_the_window_without_changes_asks_nothing(cx: &mut TestAppContext) {
    let (_workspace, cx) = open_workspace(cx);
    cx.simulate_keystrokes("cmd-n");
    cx.update(|_, cx| quit(cx));
    cx.run_until_parked();
    assert!(!cx.has_pending_prompt());
    assert!(cx.simulate_close());
    assert!(!cx.has_pending_prompt());
}

#[gpui::test]
fn files_in_a_known_language_are_highlighted(cx: &mut TestAppContext) {
    use xm_text::SyntaxKind::{Comment, Keyword};
    let folder = TestFolder::new("highlight", &["main.rs", "notes.txt"]);
    let root = std::fs::canonicalize(&folder.0).unwrap();
    std::fs::write(root.join("main.rs"), "fn main() {}\n").unwrap();
    std::fs::write(root.join("notes.txt"), "fn main() {}\n").unwrap();
    let (workspace, cx) = open_workspace(cx);
    // (text, kind) of the first highlighted piece of the active editor.
    let first_piece = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, cx| {
            let view = workspace.area.pane.read(cx).active_view().unwrap().clone();
            let editor = view.downcast::<Editor>().unwrap().read(cx);
            let span = editor.highlights().first()?.clone();
            Some((editor.buffer().text()[span.range].to_string(), span.kind))
        })
    };
    let open = |file: &str, cx: &mut gpui::VisualTestContext| {
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_file(root.join(file), window, cx)
        });
    };

    open("notes.txt", cx);
    assert_eq!(first_piece(cx), None);
    open("main.rs", cx);
    assert_eq!(first_piece(cx), Some(("fn".into(), Keyword)));

    // The colours follow what is typed, and what is undone.
    cx.simulate_input("// ");
    assert_eq!(first_piece(cx), Some(("// fn main() {}".into(), Comment)));
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(first_piece(cx), Some(("fn".into(), Keyword)));

    // An untitled tab gets the language of the name it is saved under.
    cx.simulate_keystrokes("cmd-n");
    cx.simulate_input("pub fn f() {}");
    assert_eq!(first_piece(cx), None);
    cx.simulate_keystrokes("cmd-s");
    cx.simulate_new_path_selection(|_| Some(root.join("lib.rs")));
    cx.run_until_parked();
    assert_eq!(first_piece(cx), Some(("pub".into(), Keyword)));
}

#[gpui::test]
fn the_editor_area_splits_into_panes_with_one_active(cx: &mut TestAppContext) {
    use gpui::{Modifiers, MouseButton, point};
    let (workspace, cx) = open_workspace(cx);
    let first = workspace.read_with(cx, |workspace, _| workspace.area.pane.clone());
    let second = workspace.update_in(cx, |workspace, window, cx| {
        workspace.split_pane(Direction::Right, window, cx)
    });
    cx.run_until_parked();
    // (tabs in the first pane, tabs in the second, which one is active)
    let state = |cx: &mut gpui::VisualTestContext| {
        let counts = (
            first.read_with(cx, |p, _| p.tab_count()),
            second.read_with(cx, |p, _| p.tab_count()),
        );
        let active = workspace.read_with(cx, |workspace, cx| {
            let marked: Vec<bool> = workspace
                .panes()
                .iter()
                .map(|p| p.read(cx).is_active())
                .collect();
            assert_eq!(marked.iter().filter(|marked| **marked).count(), 1);
            if workspace.area.pane == first { 1 } else { 2 }
        });
        (counts.0, counts.1, active)
    };
    // A place in the editor area, as fractions of its width and height.
    let area = workspace.read_with(cx, |workspace, _| workspace.area.bounds);
    let at = |x: f32, y: f32| {
        point(
            area.origin.x + area.size.width * x,
            area.origin.y + area.size.height * y,
        )
    };

    // The new pane is empty and active: tab actions go to it.
    assert_eq!(state(cx), (1, 0, 2));
    cx.simulate_keystrokes("cmd-n");
    assert_eq!(state(cx), (1, 1, 2));

    // A click in the left half makes the first pane active, and typing goes to its editor.
    cx.simulate_click(at(0.25, 0.5), Modifiers::default());
    assert_eq!(state(cx), (1, 1, 1));
    cx.simulate_input("left");
    cx.simulate_keystrokes("cmd-n");
    assert_eq!(state(cx), (2, 1, 1));
    assert!(first.read_with(cx, |pane, _| pane.is_tab_modified(0)));
    cx.simulate_click(at(0.75, 0.5), Modifiers::default());
    assert_eq!(state(cx), (2, 1, 2));

    // Dragging the divider resizes the two panes, each keeping a minimum width.
    let ratio = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, _| workspace.area.group.dividers()[0].ratio)
    };
    let minimum = f32::from(panes::PANE_MIN_SIZE) / f32::from(area.size.width);
    cx.simulate_mouse_down(at(0.5, 0.5), MouseButton::Left, Modifiers::default());
    assert_eq!(
        state(cx).2,
        2,
        "pressing the divider is not a click in a pane"
    );
    cx.simulate_mouse_move(at(0.7, 0.2), MouseButton::Left, Modifiers::default());
    assert!((ratio(cx) - 0.7).abs() < 0.001);
    cx.simulate_mouse_move(at(0.999, 0.5), MouseButton::Left, Modifiers::default());
    assert!((ratio(cx) - (1.0 - minimum)).abs() < 0.001);
    cx.simulate_mouse_move(at(0.3, 0.5), MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_up(at(0.3, 0.5), MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_move(at(0.6, 0.5), None, Modifiers::default());
    assert!((ratio(cx) - 0.3).abs() < 0.001);
    // The panes are where the divider says: a click at 40% is now in the second one.
    cx.simulate_click(at(0.1, 0.5), Modifiers::default());
    assert_eq!(state(cx).2, 1);
    cx.simulate_click(at(0.4, 0.5), Modifiers::default());
    assert_eq!(state(cx).2, 2);
}

#[gpui::test]
fn tabs_in_a_pane_that_is_not_active_are_still_looked_after(cx: &mut TestAppContext) {
    let folder = TestFolder::new("panes", &["notes.txt"]);
    let path = std::fs::canonicalize(&folder.0).unwrap().join("notes.txt");
    let (workspace, cx) = open_workspace(cx);
    let first = workspace.read_with(cx, |workspace, _| workspace.area.pane.clone());
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_file(&path, window, cx)
    });
    cx.simulate_input("draft");
    let second = workspace.update_in(cx, |workspace, window, cx| {
        workspace.split_pane(Direction::Down, window, cx)
    });
    let active = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, _| workspace.area.pane.clone())
    };
    assert!(active(cx) == second);

    // Opening the file again goes to its tab, in the other pane, instead of a second copy.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_file(&path, window, cx)
    });
    assert!(active(cx) == first);
    assert_eq!(second.read_with(cx, |pane, _| pane.tab_count()), 0);
    assert_eq!(active_tab(&workspace, cx), ("notes.txt".into(), true));

    // Its unsaved changes are asked about from the other pane too, which shows them.
    workspace.update(cx, |workspace, cx| workspace.activate_pane(&second, cx));
    let asking = workspace.update_in(cx, |workspace, window, cx| {
        workspace.ask_about_changes(window, cx)
    });
    cx.run_until_parked();
    assert!(cx.pending_prompt().unwrap().0.contains("notes.txt"));
    assert!(active(cx) == first);
    cx.simulate_prompt_answer("Save");
    cx.run_until_parked();
    drop(asking);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "draft");
    assert_eq!(first.read_with(cx, |pane, _| pane.tab_count()), 2);
}

#[gpui::test]
fn tab_actions_go_to_the_pane_with_the_focus(cx: &mut TestAppContext) {
    use gpui::{Modifiers, point, px};
    let (workspace, cx) = open_workspace(cx);
    let first = workspace.read_with(cx, |workspace, _| workspace.area.pane.clone());
    let second = workspace.update_in(cx, |workspace, window, cx| {
        workspace.split_pane(Direction::Right, window, cx)
    });
    cx.run_until_parked();
    let counts = |cx: &mut gpui::VisualTestContext| {
        (
            first.read_with(cx, |pane, _| pane.tab_count()),
            second.read_with(cx, |pane, _| pane.tab_count()),
        )
    };

    // The empty pane holds the focus itself, and handles the actions.
    assert_eq!(focused_tab(&workspace, cx), None);
    cx.simulate_keystrokes("cmd-n cmd-n ctrl-tab");
    assert_eq!(counts(cx), (1, 2));
    assert_eq!(focused_tab(&workspace, cx), Some(0));
    cx.simulate_keystrokes("cmd-w");
    assert_eq!(counts(cx), (1, 1));
    assert_eq!(focused_tab(&workspace, cx), Some(0));

    // The pane that has the focus handles the action, even when it is not the active one:
    // the workspace's own handler would have opened the tab in the second pane.
    first.update_in(cx, |pane, window, _| pane.focus_target().focus(window));
    cx.simulate_keystrokes("cmd-n");
    assert_eq!(counts(cx), (2, 1));
    cx.simulate_keystrokes("cmd-w");
    assert_eq!(counts(cx), (1, 1));
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.activate_pane(&second, cx);
        workspace.focus_active_tab(window, cx);
    });

    // With the focus outside every pane (a click on the title bar), the actions still
    // reach the active one.
    cx.simulate_click(point(px(300.0), px(10.0)), Modifiers::default());
    workspace.update_in(cx, |workspace, window, _| {
        assert!(workspace.focus_handle.is_focused(window));
    });
    cx.simulate_keystrokes("cmd-n");
    assert_eq!(counts(cx), (1, 2));
    assert_eq!(focused_tab(&workspace, cx), Some(1));
}

/// The tabs of every pane, in the order of the layout, with the active pane in brackets:
/// `a.rs,b.rs | [Untitled-1]`.
fn panes_state(workspace: &Entity<Workspace>, cx: &mut gpui::VisualTestContext) -> String {
    workspace.read_with(cx, |workspace, cx| {
        let describe = |id: &EntityId| {
            let pane = workspace
                .panes()
                .iter()
                .find(|pane| pane.entity_id() == *id);
            let pane = pane.expect("a pane of the layout is not kept").read(cx);
            let titles: Vec<_> = (0..pane.tab_count())
                .map(|index| pane.title(index).unwrap().to_string())
                .collect();
            match *id == workspace.area.pane.entity_id() {
                true => format!("[{}]", titles.join(",")),
                false => titles.join(","),
            }
        };
        let order = workspace.area.group.panes();
        assert_eq!(order.len(), workspace.panes().len());
        order.iter().map(describe).collect::<Vec<_>>().join(" | ")
    })
}

#[gpui::test]
fn files_dragged_onto_the_editor_area_open_there_or_in_a_split(cx: &mut TestAppContext) {
    let folder = TestFolder::new(
        "drop-on-panes",
        &["sub/inner.txt", "a.txt", "b.txt", "c.txt"],
    );
    let (workspace, cx) = open_workspace(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap()
    });
    explorer_of(&workspace, cx);
    let area = workspace.read_with(cx, |workspace, _| workspace.area.bounds);
    let at = |x: f32, y: f32| {
        point(
            area.origin.x + area.size.width * x,
            area.origin.y + area.size.height * y,
        )
    };
    let drop_target = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, _| workspace.area.drop.map(|drop| drop.side))
    };

    // While dragging, where it would land is known. With one pane, that is the whole
    // editor, even near an edge: it opens there.
    let start = explorer_row(1);
    cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
    let moved = start + point(px(10.0), px(0.0));
    cx.simulate_mouse_move(moved, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_move(at(0.5, 0.5), MouseButton::Left, Modifiers::default());
    assert_eq!(drop_target(cx), Some(None));
    cx.simulate_mouse_move(at(0.95, 0.5), MouseButton::Left, Modifiers::default());
    assert_eq!(drop_target(cx), Some(None));
    cx.simulate_mouse_up(at(0.95, 0.5), MouseButton::Left, Modifiers::default());
    cx.run_until_parked();
    assert_eq!(drop_target(cx), None);
    assert_eq!(panes_state(&workspace, cx), "[Untitled-1,a.txt]");

    // Once the editor is split, near an edge of a pane: in a new pane on that side.
    cx.dispatch_action(SplitRight);
    assert_eq!(panes_state(&workspace, cx), "Untitled-1,a.txt | [a.txt]");
    drag_explorer_row(2, at(0.95, 0.5), cx);
    assert_eq!(
        panes_state(&workspace, cx),
        "Untitled-1,a.txt | a.txt | [b.txt]"
    );

    // A file already open goes to its tab, wherever it is; no pane is made for it.
    drag_explorer_row(1, at(0.98, 0.5), cx);
    assert_eq!(
        panes_state(&workspace, cx),
        "[Untitled-1,a.txt] | a.txt | b.txt"
    );
    assert_eq!(active_tab(&workspace, cx).0, "a.txt");

    // A drag that ends elsewhere leaves nothing behind.
    drag_explorer_row(3, explorer_row(9), cx);
    assert_eq!(drop_target(cx), None);

    // From another app: several files at once, the last one active. A folder is not opened
    // while one is, and that is said.
    let root = std::fs::canonicalize(&folder.0).unwrap();
    workspace.update_in(cx, |workspace, window, cx| {
        let third = workspace.panes()[2].clone();
        let paths = vec![
            root.join("c.txt"),
            root.join("sub"),
            root.join("sub/inner.txt"),
        ];
        workspace.drop_paths(paths, &third, None, window, cx);
    });
    cx.run_until_parked();
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("Ok");
    assert_eq!(
        panes_state(&workspace, cx),
        "Untitled-1,a.txt | a.txt | [b.txt,c.txt,inner.txt]"
    );
    std::fs::remove_dir_all(&folder.0).unwrap();
}

#[gpui::test]
fn a_folder_dropped_with_no_project_opens_and_a_binary_file_shows_why_not(cx: &mut TestAppContext) {
    let folder = TestFolder::new("drop-folder", &["readme.md"]);
    std::fs::write(folder.0.join("image.bin"), [0xff, 0xfe, 0x00, 0x80]).unwrap();
    let (workspace, cx) = open_workspace(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        let pane = workspace.area.pane.clone();
        let paths = vec![folder.0.clone(), folder.0.join("image.bin")];
        workspace.drop_paths(paths, &pane, None, window, cx);
    });
    cx.run_until_parked();
    assert!(!cx.has_pending_prompt());
    let root = workspace.read_with(cx, |workspace, _| {
        let project = workspace.project().unwrap();
        project.entry(project.root()).path().to_path_buf()
    });
    assert_eq!(root, std::fs::canonicalize(&folder.0).unwrap());
    // The tab says why the file cannot be shown, instead of showing it broken.
    assert_eq!(active_tab(&workspace, cx).0, "image.bin");
    let is_editor = workspace.read_with(cx, |workspace, cx| {
        let view = workspace.area.pane.read(cx).active_view().unwrap().clone();
        view.downcast::<xm_editor::Editor>().is_ok()
    });
    assert!(!is_editor);
    std::fs::remove_dir_all(&folder.0).unwrap();
}

#[gpui::test]
fn panes_are_split_visited_and_removed_from_the_keyboard(cx: &mut TestAppContext) {
    let (workspace, cx) = open_workspace(cx);
    assert_eq!(panes_state(&workspace, cx), "[Untitled-1]");

    // Splitting opens what the active tab shows in a new pane and goes to it.
    cx.simulate_keystrokes("cmd-\\");
    assert_eq!(panes_state(&workspace, cx), "Untitled-1 | [Untitled-1]");
    assert_eq!(focused_tab(&workspace, cx), Some(0));
    cx.simulate_keystrokes("cmd-n cmd-k cmd-\\");
    let three = "Untitled-1 | Untitled-1,Untitled-2 | [Untitled-2]";
    assert_eq!(panes_state(&workspace, cx), three);

    // Next and previous go round the panes.
    cx.simulate_keystrokes("cmd-k cmd-right");
    let first = "[Untitled-1] | Untitled-1,Untitled-2 | Untitled-2";
    assert_eq!(panes_state(&workspace, cx), first);
    assert_eq!(focused_tab(&workspace, cx), Some(0));
    cx.simulate_keystrokes("cmd-k cmd-left");
    assert_eq!(panes_state(&workspace, cx), three);

    // Closing the last tab of a pane closes the pane; the one before it takes over.
    cx.simulate_keystrokes("cmd-w");
    let two = "Untitled-1 | [Untitled-1,Untitled-2]";
    assert_eq!(panes_state(&workspace, cx), two);
    assert_eq!(focused_tab(&workspace, cx), Some(1));
    cx.simulate_keystrokes("ctrl-tab cmd-w");
    assert_eq!(panes_state(&workspace, cx), "Untitled-1 | [Untitled-2]");
    assert_eq!(focused_tab(&workspace, cx), Some(0));

    // A tab moves to the next pane with its modified mark and the focus, and the pane it
    // leaves empty goes away.
    cx.simulate_input("typed");
    cx.simulate_keystrokes("ctrl-cmd-right");
    assert_eq!(panes_state(&workspace, cx), "[Untitled-1,Untitled-2]");
    assert_eq!(focused_tab(&workspace, cx), Some(1));
    assert_eq!(active_tab(&workspace, cx), ("Untitled-2".into(), true));
    // With a single pane there is nowhere to move it.
    cx.simulate_keystrokes("ctrl-cmd-right");
    assert_eq!(panes_state(&workspace, cx), "[Untitled-1,Untitled-2]");

    // A modified tab closes without a question while its text is in another tab.
    cx.simulate_keystrokes("cmd-\\ cmd-k cmd-left cmd-w");
    assert!(!cx.has_pending_prompt());
    assert_eq!(panes_state(&workspace, cx), "[Untitled-1] | Untitled-2");
    // Closing the last tab of a split pane removes the pane, once the user has answered
    // about its changes.
    cx.simulate_keystrokes("cmd-k cmd-right");
    assert_eq!(panes_state(&workspace, cx), "Untitled-1 | [Untitled-2]");
    cx.simulate_keystrokes("cmd-w");
    assert_eq!(panes_state(&workspace, cx), "Untitled-1 | [Untitled-2]");
    cx.simulate_prompt_answer("Don't Save");
    cx.run_until_parked();
    assert_eq!(panes_state(&workspace, cx), "[Untitled-1]");
    assert_eq!(focused_tab(&workspace, cx), Some(0));

    // The last pane stays, empty.
    cx.simulate_keystrokes("cmd-w");
    assert_eq!(panes_state(&workspace, cx), "[]");
    cx.simulate_keystrokes("cmd-w");
    assert_eq!(panes_state(&workspace, cx), "[]");
    assert_eq!(focused_tab(&workspace, cx), None);
    // With no tab to show, a split opens an empty pane, which Close Tab closes.
    cx.simulate_keystrokes("cmd-\\");
    assert_eq!(panes_state(&workspace, cx), " | []");
    cx.simulate_keystrokes("cmd-w");
    assert_eq!(panes_state(&workspace, cx), "[]");
    cx.simulate_keystrokes("cmd-n");
    assert_eq!(panes_state(&workspace, cx), "[Untitled-3]");
}

/// Whether each tab shows as modified, pane by pane in the order the panes were made.
fn modified_marks(workspace: &Entity<Workspace>, cx: &mut gpui::VisualTestContext) -> Vec<bool> {
    workspace.read_with(cx, |workspace, cx| {
        let marks = |pane: &Entity<Pane>| {
            let pane = pane.read(cx);
            (0..pane.tab_count()).map(|index| pane.is_tab_modified(index))
        };
        workspace.panes().iter().flat_map(marks).collect()
    })
}

#[gpui::test]
fn a_split_shows_the_same_file_in_both_panes(cx: &mut TestAppContext) {
    use xm_text::SyntaxKind::Comment;
    let folder = TestFolder::new("split-file", &["main.rs"]);
    let path = std::fs::canonicalize(&folder.0).unwrap().join("main.rs");
    std::fs::write(&path, "fn main() {}\n").unwrap();
    let (workspace, cx) = open_workspace(cx);
    cx.simulate_keystrokes("cmd-w");
    let open = |cx: &mut gpui::VisualTestContext| {
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_file(&path, window, cx)
        });
    };
    open(cx);
    cx.simulate_keystrokes("cmd-\\");
    assert_eq!(panes_state(&workspace, cx), "main.rs | [main.rs]");
    // Opening the file again finds the tab of the pane the user is in.
    open(cx);
    assert_eq!(panes_state(&workspace, cx), "main.rs | [main.rs]");

    // What is typed in one pane shows in the other, in the language's colours, and both
    // tabs are marked.
    cx.simulate_input("// ");
    let first = workspace.read_with(cx, |workspace, cx| {
        let view = workspace.panes()[0].read(cx).active_view().unwrap().clone();
        view.downcast::<Editor>().unwrap()
    });
    first.read_with(cx, |editor, _| {
        assert_eq!(editor.buffer().text(), "// fn main() {}\n");
        assert_eq!(editor.highlights()[0].kind, Comment);
    });
    assert_eq!(modified_marks(&workspace, cx), [true, true]);

    // Saving from either tab saves the file.
    cx.simulate_keystrokes("cmd-s");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "// fn main() {}\n");
    assert_eq!(modified_marks(&workspace, cx), [false, false]);

    // The changes are asked about only when the last tab of the file closes.
    cx.simulate_input("x");
    cx.simulate_keystrokes("cmd-w");
    assert!(!cx.has_pending_prompt());
    assert_eq!(panes_state(&workspace, cx), "[main.rs]");
    assert_eq!(active_tab(&workspace, cx), ("main.rs".into(), true));
    cx.simulate_keystrokes("cmd-w");
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("Don't Save");
    cx.run_until_parked();
    assert_eq!(panes_state(&workspace, cx), "[]");
}

#[gpui::test]
fn enter_goes_by_the_language_a_file_has_now(cx: &mut TestAppContext) {
    let folder = TestFolder::new("indent-after", &["a.card", "b.txt"]);
    let real = folder.0.canonicalize().unwrap();
    let (workspace, cx) = open_workspace(cx);
    // What Enter makes of `to:` in the active tab, which is left empty.
    let enter = |cx: &mut gpui::VisualTestContext| {
        cx.simulate_input("to:");
        cx.simulate_keystrokes("enter");
        let text = workspace.read_with(cx, |workspace, cx| {
            let view = workspace.area.pane.read(cx).active_view().unwrap().clone();
            let editor = view.downcast::<Editor>().unwrap();
            editor.read(cx).buffer().text()
        });
        cx.simulate_keystrokes("cmd-a backspace");
        text
    };
    let (indented, plain) = ("to:\n\t", "to:\n");

    // A file that was open before its language was known, and then a split of it.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_file(real.join("a.card"), window, cx)
    });
    assert_eq!(enter(cx), plain);
    cx.update(|_, cx| {
        let registry = cx.default_global::<LanguageIdRegistry>();
        registry.register("cards", "card", |name| name.ends_with(".card").then_some(5));
        registry.indent_after("other", "card", &[":".to_string()]);
    });
    assert_eq!(enter(cx), indented);
    cx.simulate_keystrokes("cmd-\\");
    assert_eq!(enter(cx), indented);

    // One opened now, of another language until it is renamed.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_file(real.join("b.txt"), window, cx)
    });
    assert_eq!(enter(cx), plain);
    workspace.update(cx, |workspace, cx| {
        workspace.move_open_files(&real.join("b.txt"), &real.join("b.card"), cx)
    });
    assert_eq!(enter(cx), indented);

    // A new one, when it is saved with a name.
    cx.simulate_keystrokes("cmd-n");
    assert_eq!(enter(cx), plain);
    cx.simulate_keystrokes("cmd-s");
    cx.simulate_new_path_selection(|_| Some(real.join("c.card")));
    cx.run_until_parked();
    assert_eq!(enter(cx), indented);

    // Who knew it is gone.
    cx.update(|_, cx| {
        let registry = cx.default_global::<LanguageIdRegistry>();
        registry.unregister_owner("other");
    });
    assert_eq!(enter(cx), plain);
}

#[gpui::test]
fn comments_are_written_as_the_first_plugin_of_the_language_says(cx: &mut TestAppContext) {
    let folder = TestFolder::new("comments", &["a.card"]);
    let real = folder.0.canonicalize().unwrap();
    let (workspace, cx) = open_workspace(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_file(real.join("a.card"), window, cx)
    });
    // What the key makes of `a` in the tab, which is left empty.
    let commented = |cx: &mut gpui::VisualTestContext| {
        cx.simulate_input("a");
        cx.simulate_keystrokes("cmd-/");
        let text = workspace.read_with(cx, |workspace, cx| {
            let view = workspace.area.pane.read(cx).active_view().unwrap().clone();
            let editor = view.downcast::<Editor>().unwrap();
            editor.read(cx).buffer().text()
        });
        cx.simulate_keystrokes("cmd-a backspace");
        text
    };
    assert_eq!(commented(cx), "a");
    cx.update(|_, cx| {
        let registry = cx.default_global::<LanguageIdRegistry>();
        registry.register("cards", "card", |name| name.ends_with(".card").then_some(5));
        // One that says nothing of it does not count.
        registry.comments("cards", "card", Default::default());
        for (owner, line) in [("first", "#"), ("second", "//")] {
            let line = Some(line.to_string());
            let markers = xm_editor::CommentMarkers { line, block: None };
            registry.comments(owner, "card", markers);
        }
    });
    assert_eq!(commented(cx), "# a");
    let forget = |owner: &str, cx: &mut gpui::VisualTestContext| {
        cx.update(|_, cx| {
            cx.default_global::<LanguageIdRegistry>()
                .unregister_owner(owner)
        });
    };
    forget("first", cx);
    assert_eq!(commented(cx), "// a");
    forget("second", cx);
    assert_eq!(commented(cx), "a");
}

#[gpui::test]
fn quotes_are_closed_unless_a_plugin_of_the_language_says_not(cx: &mut TestAppContext) {
    let folder = TestFolder::new("not-closed", &["a.card"]);
    let real = folder.0.canonicalize().unwrap();
    let (workspace, cx) = open_workspace(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_file(real.join("a.card"), window, cx)
    });
    // What typing a quote and a bracket makes in the tab, which is left empty.
    let typed = |cx: &mut gpui::VisualTestContext| {
        cx.simulate_input("'");
        cx.simulate_keystrokes("end");
        cx.simulate_input(" (");
        let text = workspace.read_with(cx, |workspace, cx| {
            let view = workspace.area.pane.read(cx).active_view().unwrap().clone();
            let editor = view.downcast::<Editor>().unwrap();
            editor.read(cx).buffer().text()
        });
        cx.simulate_keystrokes("cmd-a backspace");
        text
    };
    assert_eq!(typed(cx), "'' ()");
    cx.update(|_, cx| {
        let registry = cx.default_global::<LanguageIdRegistry>();
        registry.register("cards", "card", |name| name.ends_with(".card").then_some(5));
        registry.not_closed("first", "card", &['\'']);
        registry.not_closed("second", "card", &['(']);
        registry.not_closed("second", "other", &['"']);
    });
    assert_eq!(typed(cx), "' (");
    cx.update(|_, cx| {
        cx.default_global::<LanguageIdRegistry>()
            .unregister_owner("first")
    });
    assert_eq!(typed(cx), "'' (");
}

#[gpui::test]
fn a_split_starts_where_the_tab_it_came_from_is(cx: &mut TestAppContext) {
    // Enough lines to scroll.
    let folder = TestFolder::new("split-position", &["long.txt"]);
    let path = std::fs::canonicalize(&folder.0).unwrap().join("long.txt");
    std::fs::write(&path, "line\n".repeat(300) + "last").unwrap();
    let (workspace, cx) = open_workspace(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_file(&path, window, cx)
    });
    // (selection, selection and scroll) of the active editor of every pane.
    let positions = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, cx| {
            let position = |pane: &Entity<Pane>| {
                let view = pane.read(cx).active_view().unwrap().clone();
                let editor = view.downcast::<Editor>().unwrap().read(cx);
                (editor.selection(), editor.view_position())
            };
            workspace.panes().iter().map(position).collect::<Vec<_>>()
        })
    };
    let at_the_top = positions(cx)[0].clone();

    // The cursor in the middle of the last line, with a character selected: the editor
    // scrolled to show it.
    cx.simulate_keystrokes("cmd-down left shift-left");
    let before = positions(cx)[0].clone();
    assert_eq!((before.0.anchor(), before.0.head()), (1503, 1502));
    assert_ne!(before.1, at_the_top.1);

    cx.simulate_keystrokes("cmd-\\");
    assert_eq!(positions(cx), [before.clone(), before.clone()]);

    // From there on each editor goes its own way.
    cx.simulate_keystrokes("cmd-up");
    assert_eq!(positions(cx), [before, at_the_top]);
}

#[gpui::test]
fn an_untitled_tab_split_in_two_is_saved_as_one_file(cx: &mut TestAppContext) {
    let folder = TestFolder::new("split-untitled", &["other.txt"]);
    let path = std::fs::canonicalize(&folder.0).unwrap().join("lib.rs");
    let (workspace, cx) = open_workspace(cx);
    cx.simulate_input("fn f() {}");
    cx.simulate_keystrokes("cmd-k cmd-\\");
    assert_eq!(panes_state(&workspace, cx), "Untitled-1 | [Untitled-1]");
    assert_eq!(modified_marks(&workspace, cx), [true, true]);

    cx.simulate_keystrokes("cmd-s");
    cx.simulate_new_path_selection(|_| Some(path.clone()));
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "fn f() {}");
    assert_eq!(panes_state(&workspace, cx), "lib.rs | [lib.rs]");
    assert_eq!(modified_marks(&workspace, cx), [false, false]);
    // Both tabs are tabs of that file now, in its colours.
    let highlighted = workspace.read_with(cx, |workspace, cx| {
        let highlighted = |pane: &Entity<Pane>| {
            let view = pane.read(cx).active_view().unwrap().clone();
            !view
                .downcast::<Editor>()
                .unwrap()
                .read(cx)
                .highlights()
                .is_empty()
        };
        workspace
            .panes()
            .iter()
            .map(highlighted)
            .collect::<Vec<_>>()
    });
    assert_eq!(highlighted, [true, true]);
}

/// (text, where the cursor is) in the active tab of each pane.
fn editors_state(
    workspace: &Entity<Workspace>,
    cx: &mut gpui::VisualTestContext,
) -> Vec<(String, usize)> {
    workspace.read_with(cx, |workspace, cx| {
        let state = |pane: &Entity<Pane>| {
            let view = pane.read(cx).active_view().unwrap().clone();
            let editor = view.downcast::<Editor>().unwrap().read(cx);
            (editor.buffer().text(), editor.selection().head())
        };
        workspace.panes().iter().map(state).collect()
    })
}

/// Another program writes the file while the user is away from the window.
fn change_on_disk(path: &std::path::Path, text: Option<&str>, cx: &mut gpui::VisualTestContext) {
    cx.deactivate_window();
    match text {
        Some(text) => std::fs::write(path, text).unwrap(),
        None => std::fs::remove_file(path).unwrap(),
    }
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
}

#[gpui::test]
fn an_open_file_without_changes_follows_the_file_on_disk(cx: &mut TestAppContext) {
    let folder = TestFolder::new("disk-reload", &["notes.txt"]);
    let path = std::fs::canonicalize(&folder.0).unwrap().join("notes.txt");
    std::fs::write(&path, "one\ntwo\nthree\n").unwrap();
    let (workspace, cx) = open_workspace(cx);
    cx.simulate_keystrokes("cmd-w");
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_file(&path, window, cx)
    });
    // Two tabs of the file, with the cursor at the end in one and at the start in the other.
    cx.simulate_keystrokes("cmd-down cmd-\\ cmd-up");
    let text = "one\ntwo\nthree\n".to_string();
    assert_eq!(
        editors_state(&workspace, cx),
        [(text.clone(), 14), (text, 0)]
    );

    // Both tabs take the new text, and each cursor stays on the text it was on.
    change_on_disk(&path, Some("one\n2\ntwo\nthree\n"), cx);
    let text = "one\n2\ntwo\nthree\n".to_string();
    assert_eq!(
        editors_state(&workspace, cx),
        [(text.clone(), 16), (text, 0)]
    );
    assert_eq!(modified_marks(&workspace, cx), [false, false]);
    assert!(!cx.has_pending_prompt());

    // The text that came from disk is not something typed here: there is nothing to undo.
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(editors_state(&workspace, cx)[0].0, "one\n2\ntwo\nthree\n");

    // What is saved here is not taken for a change made by another program.
    cx.simulate_input("zero\n");
    cx.simulate_keystrokes("cmd-s");
    cx.deactivate_window();
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    assert!(!cx.has_pending_prompt());
    assert_eq!(
        editors_state(&workspace, cx)[0].0,
        "zero\none\n2\ntwo\nthree\n"
    );
}

#[gpui::test]
fn an_open_file_with_changes_is_not_replaced_without_asking(cx: &mut TestAppContext) {
    let folder = TestFolder::new("disk-conflict", &["notes.txt"]);
    let path = std::fs::canonicalize(&folder.0).unwrap().join("notes.txt");
    std::fs::write(&path, "one\n").unwrap();
    let (workspace, cx) = open_workspace(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_file(&path, window, cx)
    });
    cx.simulate_input("mine ");

    // The user is told, and keeps what they typed.
    change_on_disk(&path, Some("one\ntheirs\n"), cx);
    let (message, detail) = cx.pending_prompt().unwrap();
    assert_eq!(message, "notes.txt was changed by another program");
    assert!(detail.contains("unsaved changes"));
    cx.simulate_prompt_answer("Keep My Changes");
    cx.run_until_parked();
    assert_eq!(editors_state(&workspace, cx)[0].0, "mine one\n");
    assert_eq!(active_tab(&workspace, cx), ("notes.txt".into(), true));

    // The same version of the file is not asked about again.
    cx.deactivate_window();
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    assert!(!cx.has_pending_prompt());

    // A newer one is, and this time the user takes it.
    change_on_disk(&path, Some("one\ntheirs again\n"), cx);
    cx.simulate_prompt_answer("Reload from Disk");
    cx.run_until_parked();
    assert_eq!(editors_state(&workspace, cx)[0].0, "one\ntheirs again\n");
    assert_eq!(active_tab(&workspace, cx), ("notes.txt".into(), false));
}

#[gpui::test]
fn a_file_deleted_on_disk_keeps_its_tab_and_its_text(cx: &mut TestAppContext) {
    let folder = TestFolder::new("disk-deleted", &["notes.txt"]);
    let path = std::fs::canonicalize(&folder.0).unwrap().join("notes.txt");
    std::fs::write(&path, "one\n").unwrap();
    let (workspace, cx) = open_workspace(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_file(&path, window, cx)
    });

    change_on_disk(&path, None, cx);
    assert!(!cx.has_pending_prompt());
    assert_eq!(active_tab(&workspace, cx), ("notes.txt".into(), false));
    assert_eq!(editors_state(&workspace, cx)[0].0, "one\n");

    // Saving puts the file back.
    cx.simulate_input("still here ");
    cx.simulate_keystrokes("cmd-s");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "still here one\n");
}

#[gpui::test]
fn an_open_file_follows_the_file_while_the_window_is_active(cx: &mut TestAppContext) {
    let folder = TestFolder::new("disk-watch", &["src/main.rs"]);
    let outside = TestFolder::new("disk-watch-outside", &["notes.txt"]);
    let (workspace, cx) = open_workspace(cx);
    cx.simulate_keystrokes("cmd-w");
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap();
        // One in a directory of the project that the explorer never showed, one outside it.
        workspace.open_file(folder.0.join("src/main.rs"), window, cx);
        workspace.open_file(outside.0.join("notes.txt"), window, cx);
    });

    std::fs::write(folder.0.join("src/main.rs"), "fn main() {}\n").unwrap();
    std::fs::write(outside.0.join("notes.txt"), "noted\n").unwrap();
    let expected = ["fn main() {}\n", "noted\n"];
    // For a long while: with the machine busy the system takes seconds to begin a watch.
    for _ in 0..1200 {
        std::thread::sleep(std::time::Duration::from_millis(50));
        cx.executor().advance_clock(project::WATCH_INTERVAL);
        cx.run_until_parked();
        let texts = workspace.read_with(cx, |workspace, cx| {
            let text = |file: &file_tab::OpenFile| {
                let editor = workspace.editor_of(file.views[0], cx).unwrap();
                editor.read(cx).buffer().text()
            };
            workspace.open_files.iter().map(text).collect::<Vec<_>>()
        });
        if texts == expected {
            return;
        }
    }
    panic!("the files were not read again");
}

/// The rows of the Go to File popup, or `None` if it is closed.
fn finder_rows(
    workspace: &Entity<Workspace>,
    cx: &mut gpui::VisualTestContext,
) -> Option<Vec<String>> {
    workspace.read_with(cx, |workspace, cx| {
        let (finder, _) = workspace.file_finder.as_ref()?;
        let rows = finder.read(cx).rows();
        Some(rows.into_iter().map(str::to_string).collect())
    })
}

/// Waits for the popup to show these rows. The files are listed on a thread of their own,
/// and the workspace looks for a new list every `WATCH_INTERVAL` of the test's clock.
fn expect_finder_rows(
    expected: &[&str],
    workspace: &Entity<Workspace>,
    cx: &mut gpui::VisualTestContext,
) {
    for _ in 0..200 {
        cx.run_until_parked();
        if finder_rows(workspace, cx).is_some_and(|rows| rows == expected) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
        cx.executor().advance_clock(project::WATCH_INTERVAL);
    }
    panic!("the popup shows {:?}", finder_rows(workspace, cx));
}

#[gpui::test]
fn go_to_file_finds_a_file_of_the_project_and_opens_it(cx: &mut TestAppContext) {
    let files = [
        ".gitignore",
        "readme.md",
        "src/lib.rs",
        "src/main.rs",
        "target/out.rs",
    ];
    let folder = TestFolder::new("go-to-file", &files);
    std::fs::write(folder.0.join(".gitignore"), "target/\n").unwrap();
    std::fs::write(folder.0.join("src/lib.rs"), "pub mod ui;\n").unwrap();
    let (workspace, cx) = open_workspace(cx);
    cx.simulate_keystrokes("cmd-w");

    // Without a folder there is nothing to list.
    cx.simulate_keystrokes("cmd-shift-o");
    assert_eq!(finder_rows(&workspace, cx), Some(vec![]));
    cx.simulate_keystrokes("escape");
    assert_eq!(finder_rows(&workspace, cx), None);

    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap()
    });
    // Nothing typed: every file, but not what git ignores.
    cx.simulate_keystrokes("cmd-shift-o");
    let all = [".gitignore", "readme.md", "src/lib.rs", "src/main.rs"];
    expect_finder_rows(&all, &workspace, cx);

    // Typing filters, best match first; a file made meanwhile turns up.
    cx.simulate_input("rs");
    expect_finder_rows(&["src/lib.rs", "src/main.rs"], &workspace, cx);
    std::fs::write(folder.0.join("src/rows.rs"), "").unwrap();
    // The three match the same way: the shorter path first, then in the order listed.
    let with_the_new_one = ["src/lib.rs", "src/main.rs", "src/rows.rs"];
    expect_finder_rows(&with_the_new_one, &workspace, cx);

    // Down, up and enter choose the first one and open it in the active pane.
    cx.simulate_keystrokes("down down up up enter");
    assert_eq!(finder_rows(&workspace, cx), None);
    assert_eq!(panes_state(&workspace, cx), "[lib.rs]");
    assert_eq!(editors_state(&workspace, cx)[0].0, "pub mod ui;\n");
    // The keyboard is back in the editor.
    cx.simulate_input("// ");
    assert_eq!(editors_state(&workspace, cx)[0].0, "// pub mod ui;\n");

    // It is the same file the Explorer would open: no second tab.
    cx.simulate_keystrokes("cmd-shift-o");
    cx.simulate_input("srclib");
    expect_finder_rows(&["src/lib.rs"], &workspace, cx);
    cx.simulate_keystrokes("enter");
    workspace.update_in(cx, |workspace, window, cx| {
        let project = workspace.project().unwrap();
        let path = project.entry(project.root()).path().join("src/lib.rs");
        workspace.open_file(&path, window, cx)
    });
    assert_eq!(panes_state(&workspace, cx), "[lib.rs]");

    // The popup and the command palette take each other's place.
    cx.simulate_keystrokes("cmd-shift-o cmd-shift-p");
    workspace.read_with(cx, |workspace, _| {
        assert!(workspace.file_finder.is_none() && workspace.command_palette.is_some());
    });
    cx.simulate_keystrokes("cmd-shift-o");
    workspace.read_with(cx, |workspace, _| {
        assert!(workspace.file_finder.is_some() && workspace.command_palette.is_none());
    });
}

#[gpui::test]
fn go_to_file_lists_recently_opened_files_first(cx: &mut TestAppContext) {
    let files = ["readme.md", "src/lib.rs", "src/main.rs", "src/ui.rs"];
    let folder = TestFolder::new("go-to-file-recent", &files);
    let elsewhere = TestFolder::new("go-to-file-recent-elsewhere", &["notes.md"]);
    let (workspace, cx) = open_workspace(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap();
        let project = workspace.project().unwrap();
        let root = project.entry(project.root()).path().to_path_buf();
        workspace.open_file(root.join("src/main.rs"), window, cx);
        workspace.open_file(root.join("readme.md"), window, cx);
        // A file outside the project is not one Go to File can list.
        workspace.open_file(elsewhere.0.join("notes.md"), window, cx);
    });

    // Nothing typed: the recent files, most recent first, then the others as listed.
    cx.simulate_keystrokes("cmd-shift-o");
    let all = ["readme.md", "src/main.rs", "src/lib.rs", "src/ui.rs"];
    expect_finder_rows(&all, &workspace, cx);

    // `.rs` matches the three equally: the recent one first, though it is the longest,
    // then the shorter path.
    cx.simulate_input("rs");
    expect_finder_rows(&["src/main.rs", "src/ui.rs", "src/lib.rs"], &workspace, cx);
    // Recency does not beat a better match.
    cx.simulate_keystrokes("escape cmd-shift-o");
    cx.simulate_input("ui");
    expect_finder_rows(&["src/ui.rs"], &workspace, cx);

    // Opening a file puts it at the top.
    cx.simulate_keystrokes("enter cmd-shift-o");
    let all = ["src/ui.rs", "readme.md", "src/main.rs", "src/lib.rs"];
    expect_finder_rows(&all, &workspace, cx);
}

#[gpui::test]
fn go_to_file_opens_at_a_line_and_in_a_split(cx: &mut TestAppContext) {
    let folder = TestFolder::new("go-to-file-split", &["src/lib.rs", "src/main.rs"]);
    std::fs::write(folder.0.join("src/lib.rs"), "a\nb\nc\n").unwrap();
    let (workspace, cx) = open_workspace(cx);
    cx.simulate_keystrokes("cmd-w");
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap()
    });

    // `:2` is not part of the name; the cursor goes to the start of the second line.
    cx.simulate_keystrokes("cmd-shift-o");
    cx.simulate_input("lib:2");
    expect_finder_rows(&["src/lib.rs"], &workspace, cx);
    cx.simulate_keystrokes("enter");
    assert_eq!(panes_state(&workspace, cx), "[lib.rs]");
    cx.simulate_input("x");
    assert_eq!(editors_state(&workspace, cx), [("a\nxb\nc\n".into(), 3)]);

    // Cmd+Enter opens it in a new pane to the right.
    cx.simulate_keystrokes("cmd-shift-o");
    cx.simulate_input("main");
    expect_finder_rows(&["src/main.rs"], &workspace, cx);
    cx.simulate_keystrokes("cmd-enter");
    assert_eq!(panes_state(&workspace, cx), "lib.rs | [main.rs]");

    // A file that has a tab is split from that tab: one more editor of the same document.
    // A line past the end goes to the last one.
    cx.simulate_keystrokes("cmd-shift-o");
    cx.simulate_input("lib:99");
    expect_finder_rows(&["src/lib.rs"], &workspace, cx);
    cx.simulate_keystrokes("cmd-enter");
    assert_eq!(panes_state(&workspace, cx), "lib.rs | [lib.rs] | main.rs");
    cx.simulate_input("y");
    let lib = workspace.read_with(cx, |workspace, cx| {
        let view = workspace.area.pane.read(cx).active_view().unwrap().clone();
        let editor = view.downcast::<Editor>().unwrap().read(cx);
        (editor.buffer().text(), editor.selection().head())
    });
    assert_eq!(lib, ("a\nxb\nc\ny".into(), 8));
}

#[gpui::test]
fn go_to_file_lists_ignored_files_when_asked(cx: &mut TestAppContext) {
    let files = [".gitignore", "src/lib.rs", "target/out.rs"];
    let folder = TestFolder::new("go-to-file-ignored", &files);
    std::fs::write(folder.0.join(".gitignore"), "target/\n").unwrap();
    let (workspace, cx) = open_workspace(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap()
    });
    let toggle = |cx: &mut gpui::VisualTestContext| {
        workspace.update(cx, |workspace, cx| {
            let (finder, _) = workspace.file_finder.as_ref().unwrap();
            finder.update(cx, |finder, cx| finder.toggle_include_ignored(cx));
        });
    };

    // Off at first.
    cx.simulate_keystrokes("cmd-shift-o");
    cx.simulate_input("rs");
    expect_finder_rows(&["src/lib.rs"], &workspace, cx);

    // Ticked: the ignored file turns up, and the popup stays open.
    toggle(cx);
    expect_finder_rows(&["src/lib.rs", "target/out.rs"], &workspace, cx);

    // It stays ticked the next time the popup opens.
    cx.simulate_keystrokes("escape cmd-shift-o");
    let all = [".gitignore", "src/lib.rs", "target/out.rs"];
    expect_finder_rows(&all, &workspace, cx);

    // Unticked: gone again.
    toggle(cx);
    expect_finder_rows(&[".gitignore", "src/lib.rs"], &workspace, cx);
}

/// The Search panel of the window, once it was shown.
fn search_panel(
    workspace: &Entity<Workspace>,
    cx: &mut gpui::VisualTestContext,
) -> Entity<SearchPanel> {
    workspace.read_with(cx, |workspace, _| {
        let view = workspace.panel_view(SearchPanel::ID).unwrap().clone();
        view.downcast::<SearchPanel>().unwrap()
    })
}

/// Waits for the Search panel to show these rows and this line under the fields. The
/// search starts after a pause in the test's clock and runs on a thread of its own.
fn expect_search(
    rows: &[&str],
    status: Option<&str>,
    workspace: &Entity<Workspace>,
    cx: &mut gpui::VisualTestContext,
) {
    let panel = search_panel(workspace, cx);
    let state = |cx: &mut gpui::VisualTestContext| {
        panel.read_with(cx, |panel, cx| {
            let query = panel.fields()[0].read(cx).buffer().text();
            (query, panel.rows_text(cx), panel.status_text(cx))
        })
    };
    for _ in 0..100 {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(200));
        cx.run_until_parked();
        let (_, shown, shown_status) = state(cx);
        if shown == rows && shown_status.as_deref() == status {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    panic!("the Search panel shows {:?}", state(cx));
}

#[gpui::test]
fn go_to_file_and_find_in_files_leave_out_what_the_settings_exclude(cx: &mut TestAppContext) {
    let files = ["src/a.rs", "dist/b.rs", "notes.md", "settings.toml"];
    let folder = TestFolder::new("excludes", &files);
    for file in ["src/a.rs", "dist/b.rs", "notes.md"] {
        std::fs::write(folder.0.join(file), "foo\n").unwrap();
    }
    let settings = folder.0.join("settings.toml");
    let write = |text: &str| std::fs::write(&settings, text).unwrap();
    write("files.exclude = ['dist/', 'settings.toml']\nsearch.exclude = ['*.md']\n");
    cx.update(|cx| {
        let mut registry = xm_settings::SettingsRegistry::default();
        register_exclude_settings(&mut registry).unwrap();
        init_settings(registry, Some(settings.clone()), cx);
    });
    let (workspace, cx) = open_workspace(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap()
    });

    // Go to File: what files.exclude names is out, unless ignored files are included.
    cx.simulate_keystrokes("cmd-shift-o");
    expect_finder_rows(&["notes.md", "src/a.rs"], &workspace, cx);
    workspace.update(cx, |workspace, cx| {
        let (finder, _) = workspace.file_finder.as_ref().unwrap();
        finder.update(cx, |finder, cx| finder.toggle_include_ignored(cx));
    });
    let all = ["dist/b.rs", "notes.md", "settings.toml", "src/a.rs"];
    expect_finder_rows(&all, &workspace, cx);
    // Those shown only because of the tick say what hid them.
    let reasons = workspace.read_with(cx, |workspace, cx| {
        let (finder, _) = workspace.file_finder.as_ref().unwrap();
        finder.read(cx).reasons()
    });
    let exclude = Some("files.exclude");
    assert_eq!(reasons, [exclude, None, exclude, None]);
    assert!(cx.debug_bounds("go-to-file-hidden-0").is_some());
    workspace.update(cx, |workspace, cx| {
        let (finder, _) = workspace.file_finder.as_ref().unwrap();
        finder.update(cx, |finder, cx| finder.toggle_include_ignored(cx));
    });
    cx.simulate_keystrokes("escape");

    // Find in Files: also what search.exclude names.
    cx.simulate_keystrokes("cmd-shift-f");
    cx.simulate_input("foo");
    let a = ["src/a.rs", "  1: [foo]"];
    expect_search(&a, Some("1 result in 1 file"), &workspace, cx);

    // The settings change: the open search and Go to File follow.
    write("files.exclude = ['src', 'settings.toml']\n");
    let found = ["dist/b.rs", "  1: [foo]", "notes.md", "  1: [foo]"];
    expect_search(&found, Some("2 results in 2 files"), &workspace, cx);
    cx.simulate_keystrokes("cmd-shift-o");
    expect_finder_rows(&["dist/b.rs", "notes.md"], &workspace, cx);
}

#[gpui::test]
fn find_in_files_searches_the_project_as_the_user_types(cx: &mut TestAppContext) {
    let folder = TestFolder::new("find-in-files", &["src/lib.rs", "src/main.rs", "notes.md"]);
    std::fs::write(
        folder.0.join("src/lib.rs"),
        "pub fn foo() {}\n    foo_bar(Foo);\n",
    )
    .unwrap();
    std::fs::write(folder.0.join("src/main.rs"), "fn main() { foo() }\n").unwrap();
    std::fs::write(folder.0.join("notes.md"), "nothing\n").unwrap();
    let (workspace, cx) = open_workspace(cx);
    cx.simulate_keystrokes("cmd-w");
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap();
        let project = workspace.project().unwrap();
        let path = project.entry(project.root()).path().join("src/main.rs");
        workspace.open_file(path, window, cx);
    });

    // The word selected in the editor is the query; the panel shows, the field has the
    // keyboard and the results come.
    cx.simulate_keystrokes("right right right shift-alt-right cmd-shift-f");
    workspace.read_with(cx, |workspace, _| {
        assert!(workspace.side_dock.is_visible());
        assert_eq!(
            workspace.active_panel().map(|id| id.as_ref()),
            Some(SearchPanel::ID)
        );
    });
    let main = ["src/main.rs", "  1: fn [main]() { foo() }"];
    expect_search(&main, Some("1 result in 1 file"), &workspace, cx);

    // Typing replaces the selected query.
    cx.simulate_input("foo");
    let foo = [
        "src/lib.rs",
        "  1: pub fn [foo]() {}",
        "  2:     [foo]_bar([Foo]);",
        "src/main.rs",
        "  1: fn main() { [foo]() }",
    ];
    expect_search(&foo, Some("4 results in 2 files"), &workspace, cx);

    // The toggles narrow it down.
    let panel = search_panel(&workspace, cx);
    let toggle = |toggle, cx: &mut gpui::VisualTestContext| {
        panel.update(cx, |panel, cx| panel.toggle(toggle, cx));
    };
    toggle(search_panel::Toggle::MatchCase, cx);
    toggle(search_panel::Toggle::WholeWord, cx);
    let whole = [
        "src/lib.rs",
        "  1: pub fn [foo]() {}",
        "src/main.rs",
        "  1: fn main() { [foo]() }",
    ];
    expect_search(&whole, Some("2 results in 2 files"), &workspace, cx);

    // A file collapses to its name.
    panel.update(cx, |panel, cx| panel.toggle_file(0, cx));
    let collapsed = ["src/lib.rs", "src/main.rs", "  1: fn main() { [foo]() }"];
    expect_search(&collapsed, Some("2 results in 2 files"), &workspace, cx);

    // An invalid regular expression is said instead of searching.
    toggle(search_panel::Toggle::Regex, cx);
    cx.simulate_input("(");
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(200));
    cx.run_until_parked();
    let status = panel
        .read_with(cx, |panel, cx| panel.status_text(cx))
        .unwrap();
    assert!(status.starts_with("Invalid regular expression"), "{status}");
    assert_eq!(
        panel.read_with(cx, |panel, cx| panel.rows_text(cx)),
        [] as [String; 0]
    );
}

#[gpui::test]
fn the_search_panel_keeps_its_results_and_reads_unsaved_edits(cx: &mut TestAppContext) {
    let folder = TestFolder::new("find-in-files-unsaved", &["a.rs", "b.rs", "target/c.rs"]);
    std::fs::write(folder.0.join(".gitignore"), "target/\n").unwrap();
    for file in ["a.rs", "b.rs", "target/c.rs"] {
        std::fs::write(folder.0.join(file), "old\n").unwrap();
    }
    let (workspace, cx) = open_workspace(cx);
    cx.simulate_keystrokes("cmd-w");
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap();
        let project = workspace.project().unwrap();
        let path = project.entry(project.root()).path().join("a.rs");
        workspace.open_file(path, window, cx);
    });
    // Not saved: the search reads the editor, not the disk.
    cx.simulate_input("new ");
    cx.simulate_keystrokes("cmd-shift-f");
    cx.simulate_input("new");
    expect_search(
        &["a.rs", "  1: [new] old"],
        Some("1 result in 1 file"),
        &workspace,
        cx,
    );

    // Only the query shows at first; the arrow opens the replace field, `···` the include
    // and exclude fields.
    let panel = search_panel(&workspace, cx);
    assert_eq!(
        panel.read_with(cx, |panel, _| panel.open_parts()),
        (false, false)
    );
    panel.update(cx, |panel, cx| {
        panel.toggle_replace(cx);
        panel.toggle_details(cx);
    });
    assert_eq!(
        panel.read_with(cx, |panel, _| panel.open_parts()),
        (true, true)
    );

    // What git ignores is never searched.
    let [query, _, exclude, _] = panel.read_with(cx, |panel, _| panel.fields());
    let set = |editor: &Entity<Editor>, text: &str, cx: &mut gpui::VisualTestContext| {
        let document = editor.read_with(cx, |editor, _| editor.document().clone());
        document.update(cx, |document, cx| document.reload(text, cx));
    };
    set(&query, "old", cx);
    let both = ["a.rs", "  1: new [old]", "b.rs", "  1: [old]"];
    expect_search(&both, Some("2 results in 2 files"), &workspace, cx);
    // Nor what the user excludes.
    set(&exclude, "a.rs", cx);
    expect_search(
        &["b.rs", "  1: [old]"],
        Some("1 result in 1 file"),
        &workspace,
        cx,
    );
    set(&exclude, "", cx);
    expect_search(&both, Some("2 results in 2 files"), &workspace, cx);

    // Another panel and back: the same query and results.
    workspace.update(cx, |workspace, cx| {
        workspace.select_panel(&"explorer".into(), cx)
    });
    cx.run_until_parked();
    workspace.update(cx, |workspace, cx| {
        workspace.select_panel(&SearchPanel::ID.into(), cx)
    });
    cx.run_until_parked();
    let text = query.read_with(cx, |editor, _| editor.buffer().text());
    assert_eq!(text, "old");
    expect_search(&both, Some("2 results in 2 files"), &workspace, cx);
}

/// The title of the active tab and what its editor has selected.
fn active_selection(
    workspace: &Entity<Workspace>,
    cx: &mut gpui::VisualTestContext,
) -> (String, std::ops::Range<usize>) {
    workspace.read_with(cx, |workspace, cx| {
        let pane = workspace.area.pane.read(cx);
        let title = pane.active_title().unwrap().to_string();
        let editor = pane
            .active_view()
            .unwrap()
            .clone()
            .downcast::<Editor>()
            .unwrap();
        let selection = editor.read(cx).selection();
        (title, selection.anchor()..selection.head())
    })
}

#[gpui::test]
fn search_results_are_opened_and_walked_through(cx: &mut TestAppContext) {
    let folder = TestFolder::new("search-navigation", &["a.rs", "b.rs"]);
    std::fs::write(folder.0.join("a.rs"), "foo foo\nbar\n").unwrap();
    std::fs::write(folder.0.join("b.rs"), "x foo\n").unwrap();
    let (workspace, cx) = open_workspace(cx);
    cx.simulate_keystrokes("cmd-w");
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap()
    });
    cx.simulate_keystrokes("cmd-shift-f");
    cx.simulate_input("foo");
    let all = ["a.rs", "  1: [foo] [foo]", "b.rs", "  1: x [foo]"];
    expect_search(&all, Some("3 results in 2 files"), &workspace, cx);
    let panel = search_panel(&workspace, cx);
    let selected = |cx: &mut gpui::VisualTestContext| {
        let selected = panel.read_with(cx, |panel, cx| panel.selected_text(cx));
        selected.map(|(row, matched)| (row.trim().to_string(), matched))
    };

    // Up and Down move through the tree; Enter opens the line at its match.
    panel.update_in(cx, |panel, window, cx| panel.focus_results(window, cx));
    cx.simulate_keystrokes("down down down up");
    assert_eq!(selected(cx), Some(("b.rs".into(), 0)));
    cx.simulate_keystrokes("up enter");
    assert_eq!(active_selection(&workspace, cx), ("a.rs".into(), 0..3));

    // F4 and Shift+F4 walk through every match from the editor, round and round.
    cx.simulate_keystrokes("f4");
    assert_eq!(active_selection(&workspace, cx), ("a.rs".into(), 4..7));
    assert_eq!(selected(cx), Some(("1: [foo] [foo]".into(), 1)));
    cx.simulate_keystrokes("f4");
    assert_eq!(active_selection(&workspace, cx), ("b.rs".into(), 2..5));
    cx.simulate_keystrokes("f4");
    assert_eq!(active_selection(&workspace, cx), ("a.rs".into(), 0..3));
    cx.simulate_keystrokes("shift-f4");
    assert_eq!(active_selection(&workspace, cx), ("b.rs".into(), 2..5));

    // Collapse All, and again to expand them all.
    panel.update(cx, |panel, cx| panel.toggle_all(cx));
    expect_search(
        &["a.rs", "b.rs"],
        Some("3 results in 2 files"),
        &workspace,
        cx,
    );
    panel.update(cx, |panel, cx| panel.toggle_all(cx));
    expect_search(&all, Some("3 results in 2 files"), &workspace, cx);

    // Dismissing its only line takes the file off the list; Refresh searches again.
    panel.update(cx, |panel, cx| {
        panel.dismiss(search_panel::Row::Line(1, 0), cx)
    });
    expect_search(&all[..2], Some("2 results in 1 file"), &workspace, cx);
    std::fs::write(folder.0.join("b.rs"), "foo\n").unwrap();
    panel.update(cx, |panel, cx| panel.refresh(cx));
    let refreshed = ["a.rs", "  1: [foo] [foo]", "b.rs", "  1: [foo]"];
    expect_search(&refreshed, Some("3 results in 2 files"), &workspace, cx);

    // Clear empties the query and the results.
    panel.update(cx, |panel, cx| panel.clear(cx));
    expect_search(&[], None, &workspace, cx);
}

#[gpui::test]
fn replace_in_files_changes_open_buffers_and_files_on_disk(cx: &mut TestAppContext) {
    let folder = TestFolder::new("replace-in-files", &["a.rs", "b.rs"]);
    std::fs::write(folder.0.join("a.rs"), "call f(1)\n").unwrap();
    std::fs::write(folder.0.join("b.rs"), "\u{feff}g(2) h(3)\r\nend\r\n").unwrap();
    let (workspace, cx) = open_workspace(cx);
    cx.simulate_keystrokes("cmd-w");
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap();
        let project = workspace.project().unwrap();
        let path = project.entry(project.root()).path().join("a.rs");
        workspace.open_file(path, window, cx);
    });

    // Cmd+Shift+H shows the replace field; a regular expression's groups go in the
    // replacement, and each match shows what replaces it.
    cx.simulate_keystrokes("cmd-shift-h");
    let panel = search_panel(&workspace, cx);
    assert_eq!(
        panel.read_with(cx, |panel, _| panel.open_parts()),
        (true, false)
    );
    panel.update(cx, |panel, cx| {
        panel.toggle(search_panel::Toggle::Regex, cx)
    });
    cx.simulate_input(r"(\w)\((\d)\)");
    let [_, _, _, replace] = panel.read_with(cx, |panel, _| panel.fields());
    let document = replace.read_with(cx, |editor, _| editor.document().clone());
    document.update(cx, |document, cx| document.reload("${2}_$1", cx));
    let previews = [
        "a.rs",
        "  1: call [f(1)→1_f]",
        "b.rs",
        "  1: [g(2)→2_g] [h(3)→3_h]",
    ];
    expect_search(&previews, Some("3 results in 2 files"), &workspace, cx);

    // One line of an open file: through its editor, unsaved, and undone with Cmd+Z.
    let replace_line = |cx: &mut gpui::VisualTestContext| {
        panel.update(cx, |panel, cx| {
            panel.replace_rows(&[search_panel::Row::Line(0, 0)], cx)
        });
    };
    replace_line(cx);
    assert_eq!(editors_state(&workspace, cx)[0].0, "call 1_f\n");
    assert_eq!(
        std::fs::read_to_string(folder.0.join("a.rs")).unwrap(),
        "call f(1)\n"
    );
    let notice = panel.read_with(cx, |panel, _| panel.notice().map(str::to_string));
    assert_eq!(notice.as_deref(), Some("Replaced 1 occurrence in 1 file."));
    expect_search(&previews[2..], Some("2 results in 1 file"), &workspace, cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.focus_active_tab(window, cx)
    });
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(editors_state(&workspace, cx)[0].0, "call f(1)\n");
    // The results follow, and what was replaced is said no more. The same for Redo.
    let notice = |cx: &mut gpui::VisualTestContext| {
        panel.read_with(cx, |panel, _| panel.notice().map(str::to_string))
    };
    expect_search(&previews, Some("3 results in 2 files"), &workspace, cx);
    assert_eq!(notice(cx), None);
    cx.simulate_keystrokes("cmd-shift-z");
    expect_search(&previews[2..], Some("2 results in 1 file"), &workspace, cx);
    cx.simulate_keystrokes("cmd-z");
    expect_search(&previews, Some("3 results in 2 files"), &workspace, cx);

    // Replace All asks first; a file that is not open is changed on disk, keeping its
    // line endings and byte order mark, which is not of the first line.
    panel.update_in(cx, |panel, window, cx| panel.replace_all(window, cx));
    cx.simulate_prompt_answer("Replace");
    cx.run_until_parked();
    let written = std::fs::read_to_string(folder.0.join("b.rs")).unwrap();
    assert_eq!(written, "\u{feff}2_g 3_h\r\nend\r\n");
    let said = "Replaced 3 occurrences in 2 files; 1 file not open saved on disk.";
    assert_eq!(notice(cx).as_deref(), Some(said));
    expect_search(&[], Some("No results found"), &workspace, cx);

    // Undone as one: the matches of the file on disk are back too.
    cx.simulate_keystrokes("cmd-z");
    expect_search(&previews, Some("3 results in 2 files"), &workspace, cx);
    assert_eq!(notice(cx), None);
    cx.simulate_keystrokes("cmd-shift-z");
    expect_search(&[], Some("No results found"), &workspace, cx);
    cx.simulate_keystrokes("cmd-z");

    // A replacement in a single open file is that tab's to undo: once the file is closed
    // and opened again there is nothing to take back.
    expect_search(&previews, Some("3 results in 2 files"), &workspace, cx);
    replace_line(cx);
    cx.simulate_keystrokes("cmd-s cmd-w");
    workspace.update_in(cx, |workspace, window, cx| {
        let project = workspace.project().unwrap();
        let path = project.entry(project.root()).path().join("a.rs");
        workspace.open_file(path, window, cx);
    });
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(editors_state(&workspace, cx)[0].0, "call 1_f\n");
}

#[gpui::test]
fn a_replace_in_files_is_undone_and_redone_as_one(cx: &mut TestAppContext) {
    let folder = TestFolder::new("replace-undo", &["a.rs", "b.rs", "c.rs"]);
    let (workspace, cx) = open_workspace(cx);
    cx.simulate_keystrokes("cmd-w");
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap()
    });
    let root = workspace.read_with(cx, |workspace, _| {
        let project = workspace.project().unwrap();
        project.entry(project.root()).path().to_path_buf()
    });
    let path = |name: &str| root.join(name);
    for (name, text) in [
        ("a.rs", "one a\n"),
        ("b.rs", "one b\r\n"),
        ("c.rs", "c\none\n"),
    ] {
        std::fs::write(path(name), text).unwrap();
    }
    let open = |name: &str, cx: &mut gpui::VisualTestContext| {
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_file(path(name), window, cx);
        });
        cx.run_until_parked();
    };
    // Replaces `from` with `to` at the start of a line of each file.
    let replace = |files: &[(&str, usize)], from: &str, to: &str, rest: [&str; 3], cx: &mut _| {
        let files = files.iter().zip(rest).map(|((name, line), rest)| {
            let found = xm_project::LineMatch {
                line: *line,
                text: format!("{from}{rest}"),
                ranges: std::iter::once(0..from.len()).collect(),
            };
            crate::replace::FileReplacement {
                path: name.to_string(),
                lines: vec![(found, vec![to.to_string()])],
            }
        });
        let files = files.collect();
        let cx: &mut gpui::VisualTestContext = cx;
        let report = std::rc::Rc::new(std::cell::RefCell::new(None));
        let told = report.clone();
        workspace.update(cx, |workspace, cx| {
            workspace.apply_replacements(files, cx, move |_, report, _| {
                *told.borrow_mut() = Some(report);
            });
        });
        report
            .take()
            .expect("the files of this machine answer at once")
    };
    let all = [("a.rs", 0), ("b.rs", 0), ("c.rs", 1)];
    // The text of each file: in its tab if it is open, else on disk.
    let state = |cx: &mut gpui::VisualTestContext| {
        ["a.rs", "b.rs", "c.rs"].map(|name| {
            let document = workspace.read_with(cx, |it, cx| it.document_of(&path(name), cx));
            let text = document.map(|it| it.read_with(cx, |it, _| it.buffer().text()));
            text.unwrap_or_else(|| std::fs::read_to_string(path(name)).unwrap())
        })
    };
    let center = cx.update(|_, cx| NotificationCenter::global(cx));
    let said = |cx: &mut gpui::VisualTestContext| -> Vec<String> {
        center.read_with(cx, |center, _| {
            let texts = center.shown().map(|(_, shown)| shown.text.to_string());
            texts.collect()
        })
    };
    let before = ["one a\n", "one b\r\n", "c\none\n"];
    let after = ["two a\n", "two b\r\n", "c\ntwo\n"];

    // From a file that was open: its document and the files on disk go back together.
    open("a.rs", cx);
    let report = replace(&all, "one", "two", [" a", " b", ""], cx);
    assert_eq!((report.replaced, report.written), (3, 2));
    assert_eq!(state(cx), after);
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(state(cx), before);
    cx.simulate_keystrokes("cmd-shift-z");
    assert_eq!(state(cx), after);
    cx.simulate_keystrokes("cmd-z");

    // With no file open: from one that is opened afterwards, whose tab shows it, and back.
    cx.simulate_keystrokes("cmd-w");
    replace(&all, "one", "two", [" a", " b", ""], cx);
    replace(&[("c.rs", 1)], "two", "three", ["", "", ""], cx);
    open("b.rs", cx);
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(state(cx)[..2], after[..2], "c.rs changed since");
    assert_eq!(said(cx).len(), 1);
    open("c.rs", cx);
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(state(cx), after);
    cx.simulate_keystrokes("cmd-shift-z");
    assert_eq!(state(cx), ["two a\n", "two b\r\n", "c\nthree\n"]);
    cx.simulate_keystrokes("cmd-z");
    let on_disk = std::fs::read_to_string(path("c.rs")).unwrap();
    assert_eq!(on_disk, "c\ntwo\n");

    // A file opened since with changes that are not saved stops it, and keeps them.
    replace(
        &[("a.rs", 0), ("c.rs", 1)],
        "two",
        "one",
        [" a", "", ""],
        cx,
    );
    open("a.rs", cx);
    cx.simulate_input("x");
    open("c.rs", cx);
    let changed = ["xone a\n", "two b\r\n", "c\none\n"];
    assert_eq!(state(cx), changed);
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(state(cx), changed);
    let said = said(cx);
    assert!(
        said.last().unwrap().contains("a.rs changed since"),
        "{said:?}"
    );
}

#[gpui::test]
fn notifications_stack_and_are_dismissed_by_a_click_or_by_time(cx: &mut TestAppContext) {
    let (_workspace, cx) = open_workspace(cx);
    let center = cx.update(|_, cx| NotificationCenter::global(cx));
    let shown = |cx: &mut gpui::VisualTestContext| -> Vec<String> {
        center.read_with(cx, |center, _| {
            center
                .shown()
                .map(|(_, shown)| shown.text.to_string())
                .collect()
        })
    };

    // Posted without a window at hand; shown oldest first, so the newest is at the bottom.
    for (level, text) in [
        (NotificationLevel::Error, "an error"),
        (NotificationLevel::Info, "some news"),
        (NotificationLevel::Warning, "a warning"),
    ] {
        cx.update(|_, cx| notify(Notification::new(level, "Test", text), cx));
    }
    cx.run_until_parked();
    assert_eq!(shown(cx), ["an error", "some news", "a warning"]);

    // A toast goes with its close button, not with a click on its text.
    let click = |selector: &'static str, cx: &mut gpui::VisualTestContext| {
        let bounds = cx.debug_bounds(selector).expect("drawn");
        cx.simulate_click(bounds.center(), Modifiers::default());
    };
    click("notification-text-2", cx);
    assert_eq!(shown(cx), ["an error", "some news", "a warning"]);
    click("notification-close-2", cx);
    assert_eq!(shown(cx), ["an error", "some news"]);

    // Information goes away by itself; an error stays until dismissed.
    cx.executor().advance_clock(INFO_LIFETIME);
    cx.run_until_parked();
    assert_eq!(shown(cx), ["an error"]);
    click("notification-close-0", cx);
    assert!(shown(cx).is_empty());
}

#[gpui::test]
fn toasts_show_the_start_of_long_messages_and_only_the_newest_few(cx: &mut TestAppContext) {
    let (_workspace, cx) = open_workspace(cx);
    let center = cx.update(|_, cx| NotificationCenter::global(cx));
    let post = |text: String, cx: &mut gpui::VisualTestContext| {
        let error = Notification::new(NotificationLevel::Error, "Test", text);
        cx.update(|_, cx| notify(error, cx));
        cx.run_until_parked();
    };
    let height = |selector: &'static str, cx: &mut gpui::VisualTestContext| {
        cx.debug_bounds(selector).expect("drawn").size.height
    };
    let click = |selector: &'static str, cx: &mut gpui::VisualTestContext| {
        let bounds = cx.debug_bounds(selector).expect("drawn");
        cx.simulate_click(bounds.center(), Modifiers::default());
    };

    // A message of two hundred lines: its toast is a few lines tall. A click on the text
    // shows more of it, up to a height where it scrolls; another click, the start again.
    let lines: Vec<String> = (0..200).map(|line| format!("line {line}")).collect();
    post(lines.join("\n"), cx);
    post("short".into(), cx);
    let (short, long) = (
        height("notification-text-1", cx),
        height("notification-text-0", cx),
    );
    assert!(
        (long - short * 4.0).abs() < px(2.0),
        "{long:?} for 4 lines of {short:?}"
    );
    click("notification-text-0", cx);
    assert!(center.read_with(cx, |center, _| center.is_expanded(0)));
    assert_eq!(height("notification-text-0", cx), px(320.0));
    click("notification-text-0", cx);
    assert_eq!(height("notification-text-0", cx), long);
    // A message that fits has nothing more to show.
    click("notification-text-1", cx);
    assert!(!center.read_with(cx, |center, _| center.is_expanded(1)));

    // Six notifications: the newest four have a toast, the others are counted, and get
    // theirs when there is room.
    assert!(cx.debug_bounds("notifications-more").is_none());
    for number in 2..6 {
        post(format!("number {number}"), cx);
    }
    let viewport = cx.update(|window, _| window.viewport_size());
    let on_screen = |selector: &'static str, cx: &mut gpui::VisualTestContext| {
        let bounds = cx.debug_bounds(selector).expect("drawn");
        bounds.top() >= px(0.0) && bounds.bottom() <= viewport.height
    };
    assert!(on_screen("notifications-more", cx));
    assert!(on_screen("notification-close-2", cx) && on_screen("notification-close-5", cx));
    click("notification-close-5", cx);
    click("notification-close-4", cx);
    let left = center.read_with(cx, |center, _| center.shown().count());
    assert_eq!(left, 4);
    // The oldest is back: its close button answers.
    click("notification-close-0", cx);
    assert_eq!(center.read_with(cx, |center, _| center.shown().count()), 3);
}

#[gpui::test]
fn a_toast_with_buttons_tells_its_poster_what_the_user_chose(cx: &mut TestAppContext) {
    let (_workspace, cx) = open_workspace(cx);
    let center = cx.update(|_, cx| NotificationCenter::global(cx));
    let answers = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let ask = |text: &'static str, cx: &mut gpui::VisualTestContext| {
        let answers = answers.clone();
        let question = Notification::new(NotificationLevel::Info, "Test", text)
            .with_actions(["Yes".into(), "No".into()]);
        cx.update(|_, cx| {
            notify_with_actions(
                question,
                move |action, _| answers.borrow_mut().push((text, action)),
                cx,
            )
        })
    };
    let click = |selector: String, cx: &mut gpui::VisualTestContext| {
        // Selectors are looked up as static strings.
        let bounds = cx.debug_bounds(selector.leak()).expect("drawn");
        cx.simulate_click(bounds.center(), Modifiers::default());
        cx.run_until_parked();
    };
    let first = ask("first", cx);
    let second = ask("second", cx);
    cx.run_until_parked();

    // Information with buttons waits for an answer, however long it takes.
    cx.executor().advance_clock(INFO_LIFETIME * 2);
    cx.run_until_parked();
    assert_eq!(center.read_with(cx, |center, _| center.shown().count()), 2);

    // A button closes its toast and says which it was; the close button says none was.
    click(format!("notification-action-{second}-1"), cx);
    click(format!("notification-close-{first}"), cx);
    assert_eq!(*answers.borrow(), [("second", Some(1)), ("first", None)]);
    assert_eq!(center.read_with(cx, |center, _| center.shown().count()), 0);

    // Dismissed by other code, it is told once too.
    let third = ask("third", cx);
    center.update(cx, |center, cx| {
        center.dismiss(third, cx);
        center.dismiss(third, cx);
    });
    cx.run_until_parked();
    assert_eq!(answers.borrow()[2..], [("third", None)]);
}

#[gpui::test]
fn a_progress_toast_shows_how_far_work_got_until_it_is_over_or_cancelled(cx: &mut TestAppContext) {
    let (_workspace, cx) = open_workspace(cx);
    let center = cx.update(|_, cx| NotificationCenter::global(cx));
    let closed = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let start = |title: &'static str, cancellable: bool, cx: &mut gpui::VisualTestContext| {
        let closed = closed.clone();
        let progress = Progress {
            message: None,
            percentage: None,
            cancellable,
        };
        let work =
            Notification::new(NotificationLevel::Info, "Test", title).with_progress(progress);
        let on_close = move |action, _: &mut App| closed.borrow_mut().push((title, action));
        cx.update(|_, cx| notify_with_actions(work, on_close, cx))
    };
    let selector = |name: String| -> &'static str { name.leak() };
    let counting = start("counting", true, cx);
    let sorting = start("sorting", false, cx);
    cx.run_until_parked();

    // Work stays however long it takes, and has no close button; only the cancellable one
    // has a Cancel button.
    cx.executor().advance_clock(INFO_LIFETIME * 2);
    cx.run_until_parked();
    assert_eq!(center.read_with(cx, |center, _| center.shown().count()), 2);
    for id in [counting, sorting] {
        assert!(
            cx.debug_bounds(selector(format!("notification-close-{id}")))
                .is_none()
        );
        assert!(
            cx.debug_bounds(selector(format!("notification-progress-{id}")))
                .is_some()
        );
    }
    assert!(
        cx.debug_bounds(selector(format!("notification-cancel-{sorting}")))
            .is_none()
    );

    // How far it got: the bar is filled that far, and the message is shown.
    center.update(cx, |center, cx| {
        center.update_progress(sorting, Some("half".into()), Some(50), cx);
    });
    cx.run_until_parked();
    let bar = cx.debug_bounds(selector(format!("notification-progress-{sorting}")));
    let fill = cx.debug_bounds(selector(format!("notification-progress-fill-{sorting}")));
    let (bar, fill) = (bar.unwrap(), fill.unwrap());
    assert!((fill.size.width - bar.size.width / 2.0).abs() < px(1.0));
    let shown = center.read_with(cx, |center, _| {
        let (_, sorting) = center.shown().nth(1).unwrap();
        sorting.progress.clone().unwrap()
    });
    assert_eq!(
        (shown.message.as_ref().map(|m| m.as_ref()), shown.percentage),
        (Some("half"), Some(50))
    );

    // Cancel takes it away and says no action was chosen; the other goes when its poster
    // dismisses it.
    let cancel = cx.debug_bounds(selector(format!("notification-cancel-{counting}")));
    cx.simulate_click(cancel.unwrap().center(), Modifiers::default());
    cx.run_until_parked();
    center.update(cx, |center, cx| center.dismiss(sorting, cx));
    cx.run_until_parked();
    assert_eq!(*closed.borrow(), [("counting", None), ("sorting", None)]);
    assert_eq!(center.read_with(cx, |center, _| center.shown().count()), 0);
}

/// What the custom editors of these tests show: the path they were built for.
struct Card {
    path: std::path::PathBuf,
    focus_handle: gpui::FocusHandle,
}

impl Render for Card {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .track_focus(&self.focus_handle)
            .child(self.path.display().to_string())
    }
}

impl Focusable for Card {
    fn focus_handle(&self, _cx: &App) -> gpui::FocusHandle {
        self.focus_handle.clone()
    }
}

/// Registers a custom editor showing a [`Card`] for the files with this extension.
fn register_card_editor(
    id: &'static str,
    is_default: bool,
    extension: &'static str,
    cx: &mut gpui::VisualTestContext,
) {
    let opens = move |path: &std::path::Path| path.extension().is_some_and(|e| e == extension);
    let build =
        |path: &std::path::Path, _: Option<&Entity<Document>>, _: &mut Window, cx: &mut App| {
            let path = path.to_path_buf();
            let focus_handle = cx.focus_handle();
            CustomEditorView::new(cx.new(|_| Card { path, focus_handle }), cx)
        };
    cx.update(|_, cx| {
        let registry = cx.default_global::<CustomEditorRegistry>();
        registry.register(id, id, is_default, opens, build).unwrap();
    });
    cx.run_until_parked();
}

/// What the tabs of every pane show, pane by pane: `card` with the path's file name for a
/// [`Card`], `text` for an editor.
fn tab_kinds(workspace: &Entity<Workspace>, cx: &mut gpui::VisualTestContext) -> Vec<String> {
    workspace.read_with(cx, |workspace, cx| {
        let mut kinds = Vec::new();
        for pane in workspace.panes() {
            let pane = pane.read(cx);
            for view in (0..pane.tab_count()).filter_map(|index| pane.view(index)) {
                kinds.push(match view.clone().downcast::<Card>() {
                    Ok(card) => format!("card {}", file_tab::tab_title(&card.read(cx).path)),
                    Err(_) => "text".to_string(),
                });
            }
        }
        kinds
    })
}

#[gpui::test]
fn a_default_custom_editor_opens_its_files_in_a_tab_like_any_file(cx: &mut TestAppContext) {
    let folder = TestFolder::new("custom-editor", &["a.card", "b.txt", "c.raw"]);
    let (workspace, cx) = open_workspace(cx);
    let open = |name: &str, cx: &mut gpui::VisualTestContext| {
        let path = folder.0.join(name);
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_file(path, window, cx)
        });
        cx.run_until_parked();
    };
    let showing = |name: &str, cx: &mut gpui::VisualTestContext| {
        let path = folder.0.join(name);
        workspace.read_with(cx, |workspace, _| {
            let editor = workspace.custom_editor_showing(path);
            editor.map(ToString::to_string)
        })
    };
    register_card_editor("cards", true, "card", cx);
    register_card_editor("raw", false, "raw", cx);

    // Its own view, built for that file, in a tab that has the focus. Other files, and the
    // files of an editor that is only an option, are text.
    open("a.card", cx);
    assert_eq!(panes_state(&workspace, cx), "[Untitled-1,a.card]");
    assert_eq!(tab_kinds(&workspace, cx), ["text", "card a.card"]);
    assert_eq!(focused_tab(&workspace, cx), Some(1));
    assert_eq!(showing("a.card", cx).as_deref(), Some("cards"));
    open("b.txt", cx);
    open("c.raw", cx);
    assert_eq!(
        tab_kinds(&workspace, cx),
        ["text", "card a.card", "text", "text"]
    );
    assert_eq!(showing("c.raw", cx), None);

    // Opened again: the same tab.
    open("a.card", cx);
    assert_eq!(
        panes_state(&workspace, cx),
        "[Untitled-1,a.card,b.txt,c.raw]"
    );
    assert_eq!(focused_tab(&workspace, cx), Some(1));

    // Split: a second view of the same editor for the same file. Moved to another pane
    // (the one it leaves empty goes away), the tab is still that file's.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.split_active_tab(Direction::Right, window, cx);
        workspace.split_pane(Direction::Right, window, cx);
        workspace.focus_adjacent_pane(false, window, cx);
        workspace.move_tab_to_next_pane(window, cx);
    });
    assert_eq!(
        panes_state(&workspace, cx),
        "Untitled-1,a.card,b.txt,c.raw | [a.card]"
    );
    assert_eq!(
        tab_kinds(&workspace, cx),
        ["text", "card a.card", "text", "text", "card a.card"]
    );
    open("a.card", cx);
    assert_eq!(focused_tab(&workspace, cx), Some(0));

    // Renamed: both tabs take the new name.
    workspace.update(cx, |workspace, cx| {
        workspace.move_open_files(&folder.0.join("a.card"), &folder.0.join("z.card"), cx);
    });
    assert_eq!(
        panes_state(&workspace, cx),
        "Untitled-1,z.card,b.txt,c.raw | [z.card]"
    );
    assert_eq!(showing("z.card", cx).as_deref(), Some("cards"));
}

#[gpui::test]
fn the_files_of_a_removed_custom_editor_are_opened_again_as_text(cx: &mut TestAppContext) {
    let folder = TestFolder::new("custom-editor-removed", &["a.card", "b.txt"]);
    std::fs::write(folder.0.join("a.card"), "ace of spades").unwrap();
    let (workspace, cx) = open_workspace(cx);
    register_card_editor("cards", true, "card", cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_file(folder.0.join("a.card"), window, cx);
        workspace.split_active_tab(Direction::Right, window, cx);
        workspace.open_file(folder.0.join("b.txt"), window, cx);
    });
    assert_eq!(
        panes_state(&workspace, cx),
        "Untitled-1,a.card | [a.card,b.txt]"
    );

    // Another editor leaving changes nothing here.
    register_card_editor("other", true, "other", cx);
    cx.update(|_, cx| cx.global_mut::<CustomEditorRegistry>().unregister("other"));
    cx.run_until_parked();
    assert_eq!(
        tab_kinds(&workspace, cx),
        ["text", "card a.card", "card a.card", "text"]
    );

    // Its own leaving: one text tab where the first tab was; the user stays where they were.
    cx.update(|_, cx| cx.global_mut::<CustomEditorRegistry>().unregister("cards"));
    cx.run_until_parked();
    assert_eq!(panes_state(&workspace, cx), "Untitled-1,a.card | [b.txt]");
    assert_eq!(tab_kinds(&workspace, cx), ["text", "text", "text"]);
    assert_eq!(focused_tab(&workspace, cx), Some(0));
    workspace.read_with(cx, |workspace, cx| {
        assert!(
            workspace
                .custom_editor_showing(folder.0.join("a.card"))
                .is_none()
        );
        let view = workspace.panes()[0].read(cx).view(1).unwrap().clone();
        let editor = view.downcast::<Editor>().unwrap();
        assert_eq!(editor.read(cx).buffer().text(), "ace of spades");
    });

    // Registered again, it is the default for the file again and takes its tab back.
    register_card_editor("cards", true, "card", cx);
    assert_eq!(tab_kinds(&workspace, cx), ["text", "card a.card", "text"]);
}

#[gpui::test]
fn a_text_tab_goes_to_the_editor_that_becomes_the_default_for_its_file(cx: &mut TestAppContext) {
    let folder = TestFolder::new("late-editor", &["a.card", "b.card", "c.card", "d.txt"]);
    let (workspace, cx) = open_workspace(cx);
    // An editor that is not the default changes nothing for the files opened later.
    register_card_editor("fancy", false, "card", cx);
    workspace.update_in(cx, |workspace, window, cx| {
        for name in ["a.card", "b.card", "c.card", "d.txt"] {
            workspace.open_file(folder.0.join(name), window, cx);
        }
        // One has unsaved changes; one the user wants as text.
        workspace.open_file(folder.0.join("b.card"), window, cx);
    });
    cx.simulate_input("two of hearts");
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_file(folder.0.join("c.card"), window, cx);
        workspace.reopen_active_file(Some("fancy".into()), window, cx);
        workspace.reopen_active_file(None, window, cx);
        workspace.open_file(folder.0.join("d.txt"), window, cx);
    });
    assert_eq!(tab_kinds(&workspace, cx), ["text"; 5]);

    // The default arrives late, as a plugin's does: the untouched file goes to it, where
    // its tab was, and the user stays where they are.
    register_card_editor("cards", true, "card", cx);
    assert_eq!(
        tab_kinds(&workspace, cx),
        ["text", "card a.card", "text", "text", "text"]
    );
    assert_eq!(
        panes_state(&workspace, cx),
        "[Untitled-1,a.card,b.card,c.card,d.txt]"
    );
    assert_eq!(focused_tab(&workspace, cx), Some(4));
}

#[gpui::test]
fn reopen_with_moves_the_active_file_between_the_editors_that_are_for_it(cx: &mut TestAppContext) {
    let folder = TestFolder::new("reopen-with", &["a.card", "b.txt"]);
    std::fs::write(folder.0.join("a.card"), "ace of spades").unwrap();
    let (workspace, cx) = open_workspace(cx);
    register_card_editor("cards", true, "card", cx);
    register_card_editor("fancy", false, "card", cx);
    register_card_editor("plain", false, "txt", cx);
    let showing = |name: &str, cx: &mut gpui::VisualTestContext| {
        let path = folder.0.join(name);
        workspace.read_with(cx, |workspace, _| {
            let editor = workspace.custom_editor_showing(path);
            editor.map(ToString::to_string)
        })
    };
    // What the picker offers, once the action was run from the command palette.
    let offered = |cx: &mut gpui::VisualTestContext| {
        cx.simulate_keystrokes("cmd-shift-p");
        cx.simulate_input("reopen with");
        cx.simulate_keystrokes("enter");
        workspace.read_with(cx, |workspace, cx| {
            let (picker, _) = workspace.command_palette.as_ref().expect("the picker");
            let rows = picker.read(cx).rows();
            rows.map(ToString::to_string).collect::<Vec<_>>()
        })
    };

    // A tab without a file has nothing to reopen.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.show_reopen_with(window, cx);
        assert!(workspace.command_palette.is_none());
        workspace.open_file(folder.0.join("a.card"), window, cx);
        workspace.split_active_tab(Direction::Right, window, cx);
    });
    assert_eq!(panes_state(&workspace, cx), "Untitled-1,a.card | [a.card]");

    // The text editor and the editors for this file, default or not. Text: one tab, where
    // the user was, in place of both.
    assert_eq!(offered(cx), ["Text Editor", "cards (current)", "fancy"]);
    cx.simulate_input("text");
    cx.simulate_keystrokes("enter");
    assert_eq!(panes_state(&workspace, cx), "Untitled-1 | [a.card]");
    assert_eq!(tab_kinds(&workspace, cx), ["text", "text"]);
    assert_eq!(showing("a.card", cx), None);
    assert_eq!(focused_tab(&workspace, cx), Some(0));
    workspace.read_with(cx, |workspace, cx| {
        let view = workspace.area.pane.read(cx).active_view().unwrap().clone();
        let editor = view.downcast::<Editor>().unwrap();
        assert_eq!(editor.read(cx).buffer().text(), "ace of spades");
    });

    // From text to an editor that is only an option; escape leaves things as they are.
    assert_eq!(offered(cx), ["Text Editor (current)", "cards", "fancy"]);
    cx.simulate_keystrokes("escape");
    assert_eq!(tab_kinds(&workspace, cx), ["text", "text"]);
    assert_eq!(offered(cx).len(), 3);
    cx.simulate_input("fancy");
    cx.simulate_keystrokes("enter");
    assert_eq!(tab_kinds(&workspace, cx), ["text", "card a.card"]);
    assert_eq!(showing("a.card", cx).as_deref(), Some("fancy"));
    assert_eq!(offered(cx), ["Text Editor", "cards", "fancy (current)"]);
    cx.simulate_keystrokes("escape");

    // With unsaved changes the file stays where it is, and the user is told why.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_file(folder.0.join("b.txt"), window, cx);
    });
    cx.simulate_input("x");
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.reopen_active_file(Some("plain".into()), window, cx);
    });
    assert_eq!(showing("b.txt", cx), None);
    let warned = cx.update(|_, cx| {
        let center = NotificationCenter::global(cx);
        let texts: Vec<_> = center
            .read(cx)
            .shown()
            .map(|(_, n)| n.text.clone())
            .collect();
        texts
    });
    assert_eq!(
        warned,
        ["Save b.txt before reopening it with another editor."]
    );
}

/// What the text-backed custom editors of these tests show: the document they were given.
struct Sheet {
    document: Entity<Document>,
    focus_handle: gpui::FocusHandle,
}

impl Render for Sheet {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .track_focus(&self.focus_handle)
            .child(self.document.read(cx).buffer().text())
    }
}

impl Focusable for Sheet {
    fn focus_handle(&self, _cx: &App) -> gpui::FocusHandle {
        self.focus_handle.clone()
    }
}

/// Registers a text-backed custom editor showing a [`Sheet`] for the `.sheet` files.
fn register_sheet_editor(cx: &mut gpui::VisualTestContext) {
    let opens = |path: &std::path::Path| path.extension().is_some_and(|e| e == "sheet");
    let build =
        |_: &std::path::Path, document: Option<&Entity<Document>>, _: &mut Window, cx: &mut App| {
            let document = document
                .expect("a text-backed editor is given the text")
                .clone();
            let focus_handle = cx.focus_handle();
            let sheet = cx.new(|_| Sheet {
                document,
                focus_handle,
            });
            CustomEditorView::new(sheet, cx)
        };
    cx.update(|_, cx| {
        let registry = cx.default_global::<CustomEditorRegistry>();
        registry
            .register_text_backed("sheets", "Sheets", true, opens, build)
            .unwrap();
    });
    cx.run_until_parked();
}

/// The text of the active tab, shown by a [`Sheet`] or by a text editor.
fn active_text(workspace: &Entity<Workspace>, cx: &mut gpui::VisualTestContext) -> String {
    workspace.read_with(cx, |workspace, cx| {
        let view = workspace.area.pane.read(cx).active_view().unwrap().clone();
        let document = match view.downcast::<Sheet>() {
            Ok(sheet) => sheet.read(cx).document.clone(),
            Err(view) => {
                let editor = view.downcast::<Editor>().expect("a sheet or a text editor");
                editor.read(cx).document().clone()
            }
        };
        document.read(cx).buffer().text()
    })
}

/// Changes the text of the active tab the way a custom editor would: on the document.
fn edit_active(workspace: &Entity<Workspace>, text: &str, cx: &mut gpui::VisualTestContext) {
    workspace.update(cx, |workspace, cx| {
        let view = workspace
            .area
            .pane
            .read(cx)
            .active_view()
            .unwrap()
            .entity_id();
        let document = workspace.view_document(view, cx).unwrap();
        document.update(cx, |document, cx| document.replace(&[(0..0, text)], cx));
    });
    cx.run_until_parked();
}

#[gpui::test]
fn the_user_is_asked_once_which_default_editor_opens_a_kind_of_file(cx: &mut TestAppContext) {
    let names = [
        "a.card", "b.card", "c.card", "d.card", "e.card", "x.deck", "y.deck",
    ];
    let folder = TestFolder::new("editor-associations", &names);
    let home = TestFolder::new("editor-associations-user", &["settings.toml"]);
    let settings = home.0.join("settings.toml");
    std::fs::write(&settings, "# Mine\n").unwrap();
    cx.update(|cx| {
        let mut registry = xm_settings::SettingsRegistry::default();
        crate::register_editor_association_settings(&mut registry).unwrap();
        init_settings(registry, Some(settings.clone()), cx);
    });
    let (workspace, cx) = open_workspace(cx);
    register_card_editor("cards", true, "card", cx);
    register_card_editor("fancy", true, "card", cx);
    register_card_editor("plain", false, "card", cx);
    let open = |name: &str, cx: &mut gpui::VisualTestContext| {
        let path = folder.0.join(name);
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_file(path, window, cx)
        });
        cx.run_until_parked();
    };
    let showing = |name: &str, cx: &mut gpui::VisualTestContext| {
        let path = folder.0.join(name);
        workspace.read_with(cx, |workspace, _| {
            let editor = workspace.custom_editor_showing(path);
            editor.map(ToString::to_string)
        })
    };
    // What is asked, if anything is.
    let asked = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, cx| {
            let (picker, _) = workspace.command_palette.as_ref()?;
            let rows = picker.read(cx).rows();
            Some(rows.map(ToString::to_string).collect::<Vec<_>>())
        })
    };
    let written = || std::fs::read_to_string(&settings).unwrap();

    // The first default editor opens the file, and the user is asked. No answer: nothing
    // is written, and the next file of the kind does not ask again.
    open("a.card", cx);
    assert_eq!(showing("a.card", cx).as_deref(), Some("cards"));
    let all = ["Text Editor", "cards", "fancy", "plain"].map(str::to_owned);
    assert_eq!(asked(cx), Some(all.to_vec()));
    cx.simulate_keystrokes("escape");
    open("b.card", cx);
    assert_eq!(
        (showing("b.card", cx).as_deref(), asked(cx)),
        (Some("cards"), None)
    );
    assert_eq!(written(), "# Mine\n");

    // Reopen With asks the same for the active file: the answer is written, the file goes
    // to that editor, and the next ones open in it with no question.
    cx.simulate_keystrokes("cmd-shift-p");
    cx.simulate_input("reopen with");
    cx.simulate_keystrokes("enter");
    assert_eq!(
        asked(cx).unwrap().last().unwrap(),
        "Choose the Editor of *.card Files..."
    );
    cx.simulate_input("choose");
    cx.simulate_keystrokes("enter");
    assert_eq!(asked(cx), Some(all.to_vec()));
    cx.simulate_input("fancy");
    cx.simulate_keystrokes("enter");
    assert_eq!(
        written(),
        "# Mine\n\n[editor]\nassociations = { \"*.card\" = \"fancy\" }\n"
    );
    assert_eq!(showing("b.card", cx).as_deref(), Some("fancy"));
    assert_eq!(
        showing("a.card", cx).as_deref(),
        Some("cards"),
        "left where it is"
    );
    open("c.card", cx);
    assert_eq!(
        (showing("c.card", cx).as_deref(), asked(cx)),
        (Some("fancy"), None)
    );

    // The text editor can be the one; the longest pattern of the name counts.
    let write = |text: &str, cx: &mut gpui::VisualTestContext| {
        std::fs::write(&settings, format!("[editor.associations]\n{text}\n")).unwrap();
        cx.executor().advance_clock(xm_settings::READ_INTERVAL);
        cx.run_until_parked();
    };
    write("\"*.card\" = \"text\"\n\"*\" = \"fancy\"", cx);
    open("d.card", cx);
    assert_eq!((showing("d.card", cx), asked(cx)), (None, None));
    assert_eq!(tab_kinds(&workspace, cx).last().unwrap(), "text");

    // An editor that is not there, or not for the file, is as if nothing were written.
    write("\"*.card\" = \"gone\"", cx);
    open("e.card", cx);
    assert_eq!(showing("e.card", cx).as_deref(), Some("cards"));
    assert_eq!(asked(cx), None, "asked for the kind already");
    assert!(written().contains("gone"));

    // Editors that come when the file is open: one with unsaved changes stays as text, and
    // the other goes to the first and asks.
    open("x.deck", cx);
    cx.simulate_input("mine");
    open("y.deck", cx);
    register_card_editor("decks", true, "deck", cx);
    register_card_editor("piles", true, "deck", cx);
    assert_eq!(showing("x.deck", cx), None);
    assert_eq!(showing("y.deck", cx).as_deref(), Some("decks"));
    let decks = ["Text Editor", "decks", "piles"].map(str::to_owned);
    assert_eq!(asked(cx), Some(decks.to_vec()));
    cx.simulate_input("piles");
    cx.simulate_keystrokes("enter");
    assert_eq!(showing("y.deck", cx).as_deref(), Some("piles"));
    assert_eq!(showing("x.deck", cx), None);
    assert!(
        written().contains("\"*.deck\" = \"piles\""),
        "{}",
        written()
    );
}

#[gpui::test]
fn a_text_backed_custom_editor_works_on_a_document_like_a_text_tab(cx: &mut TestAppContext) {
    let folder = TestFolder::new("text-backed", &["a.sheet", "b.sheet"]);
    let path = std::fs::canonicalize(&folder.0).unwrap().join("a.sheet");
    std::fs::write(&path, "1,2").unwrap();
    std::fs::write(folder.0.join("b.sheet"), [0xff, 0xfe, 0x00]).unwrap();
    let (workspace, cx) = open_workspace(cx);
    register_sheet_editor(cx);

    // The editor is given the text of the file, and a split shows the same document.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_file(&path, window, cx);
        workspace.split_active_tab(Direction::Right, window, cx);
    });
    assert_eq!(
        panes_state(&workspace, cx),
        "Untitled-1,a.sheet | [a.sheet]"
    );
    assert_eq!(active_text(&workspace, cx), "1,2");
    assert_eq!(modified_marks(&workspace, cx), [false, false, false]);

    // A change marks both tabs. Undo and Redo travel the document; Save writes it.
    edit_active(&workspace, "0,", cx);
    assert_eq!(modified_marks(&workspace, cx), [false, true, true]);
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(active_text(&workspace, cx), "1,2");
    assert_eq!(modified_marks(&workspace, cx), [false, false, false]);
    cx.simulate_keystrokes("cmd-shift-z");
    assert_eq!(active_text(&workspace, cx), "0,1,2");
    cx.simulate_keystrokes("cmd-s");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "0,1,2");
    assert_eq!(modified_marks(&workspace, cx), [false, false, false]);

    // Without changes the document follows the file on disk; with changes the user is asked.
    change_on_disk(&path, Some("9"), cx);
    assert_eq!(active_text(&workspace, cx), "9");
    edit_active(&workspace, "8,", cx);
    change_on_disk(&path, Some("7"), cx);
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("Keep My Changes");
    assert_eq!(active_text(&workspace, cx), "8,9");

    // Closing one of two tabs of a modified file asks nothing; closing the last one does.
    cx.simulate_keystrokes("cmd-w");
    assert!(!cx.has_pending_prompt());
    assert_eq!(panes_state(&workspace, cx), "[Untitled-1,a.sheet]");
    cx.simulate_keystrokes("cmd-w");
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("Don't Save");
    cx.run_until_parked();
    assert_eq!(panes_state(&workspace, cx), "[Untitled-1]");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "7");

    // A file that is not text shows why, as it does for the text editor.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_file(folder.0.join("b.sheet"), window, cx);
    });
    workspace.read_with(cx, |workspace, cx| {
        let view = workspace.area.pane.read(cx).active_view().unwrap().clone();
        assert!(view.downcast::<Sheet>().is_err());
        assert_eq!(
            workspace.custom_editor_showing(folder.0.join("b.sheet")),
            None
        );
    });
}

#[gpui::test]
fn unsaved_text_moves_between_a_text_backed_editor_and_the_text_editor(cx: &mut TestAppContext) {
    let folder = TestFolder::new("text-backed-move", &["a.sheet"]);
    let path = folder.0.join("a.sheet");
    std::fs::write(&path, "1,2").unwrap();
    let (workspace, cx) = open_workspace(cx);
    register_sheet_editor(cx);
    register_card_editor("cards", false, "sheet", cx);
    let reopen = |editor: Option<&'static str>, cx: &mut gpui::VisualTestContext| {
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.reopen_active_file(editor.map(Into::into), window, cx);
        });
        cx.run_until_parked();
        let showing = workspace.read_with(cx, |workspace, _| {
            let editor = workspace.custom_editor_showing(&path);
            editor.map(ToString::to_string)
        });
        (showing, active_tab(&workspace, cx).1)
    };
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_file(&path, window, cx);
    });
    edit_active(&workspace, "0,", cx);

    // To the text editor and back: the changes and what Undo knows go along.
    assert_eq!(reopen(None, cx), (None, true));
    assert_eq!(active_text(&workspace, cx), "0,1,2");
    cx.simulate_input("x");
    assert_eq!(reopen(Some("sheets"), cx), (Some("sheets".into()), true));
    assert_eq!(active_text(&workspace, cx), "x0,1,2");
    cx.simulate_keystrokes("cmd-z cmd-z");
    assert_eq!(active_text(&workspace, cx), "1,2");
    assert!(!active_tab(&workspace, cx).1);
    cx.simulate_keystrokes("cmd-shift-z");

    // An editor that reads the file itself would lose the changes: the file stays.
    assert_eq!(reopen(Some("cards"), cx), (Some("sheets".into()), true));

    // The editor goes away: its file falls back to the text editor, changes and all.
    cx.update(|_, cx| {
        cx.global_mut::<CustomEditorRegistry>().unregister("sheets");
    });
    cx.run_until_parked();
    assert_eq!(tab_kinds(&workspace, cx), ["text", "text"]);
    assert_eq!(active_text(&workspace, cx), "0,1,2");
    assert!(active_tab(&workspace, cx).1);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "1,2");
}

#[gpui::test]
fn the_text_of_a_custom_editor_is_saved_elsewhere_and_stays_in_it(cx: &mut TestAppContext) {
    let folder = TestFolder::new("text-backed-save-as", &["a.sheet"]);
    let (path, copy) = (folder.0.join("a.sheet"), folder.0.join("b.sheet"));
    std::fs::write(&path, "1,2").unwrap();
    let (workspace, cx) = open_new_window(cx);
    register_sheet_editor(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_file(&path, window, cx);
    });
    edit_active(&workspace, "0,", cx);
    cx.dispatch_action(SaveAs);
    cx.simulate_new_path_selection(|_| Some(copy.clone()));
    cx.run_until_parked();
    assert_eq!(active_tab(&workspace, cx), ("b.sheet".into(), false));
    let editor = workspace.read_with(cx, |it, _| it.custom_editor_showing(&copy).cloned());
    assert_eq!(editor.unwrap(), "sheets");
    let read = |path| std::fs::read_to_string(path).unwrap();
    assert_eq!((read(&path), read(&copy)), ("1,2".into(), "0,1,2".into()));
}

#[gpui::test]
fn a_custom_editor_that_keeps_its_data_is_asked_to_save_undo_and_reload(cx: &mut TestAppContext) {
    use std::{cell::RefCell, rc::Rc};
    let folder = TestFolder::new("editor-data", &["a.pic"]);
    let path = folder.0.join("a.pic");
    let (workspace, cx) = open_workspace(cx);
    // What the editor was asked, whether it refuses to save, and the data of its last tab.
    let asked = Rc::new(RefCell::new(Vec::new()));
    let refuses = Rc::new(std::cell::Cell::new(false));
    let last_data = Rc::new(RefCell::new(None));
    let (log, refusing, built) = (asked.clone(), refuses.clone(), last_data.clone());
    let build = move |path: &std::path::Path,
                      _: Option<&Entity<Document>>,
                      _: &mut Window,
                      cx: &mut App| {
        let (log, refusing) = (log.clone(), refusing.clone());
        let data = cx.new(|_| {
            CustomEditorData::new(move |request, _| {
                log.borrow_mut().push(request);
                let refused = request == EditorRequest::Save && refusing.get();
                gpui::Task::ready(match refused {
                    true => Err("the disk is full".to_string()),
                    false => Ok(()),
                })
            })
        });
        *built.borrow_mut() = Some(data.clone());
        let (path, focus_handle) = (path.to_path_buf(), cx.focus_handle());
        CustomEditorView::new(cx.new(|_| Card { path, focus_handle }), cx).with_data(data)
    };
    cx.update(|_, cx| {
        let opens = |path: &std::path::Path| path.extension().is_some_and(|e| e == "pic");
        let registry = cx.default_global::<CustomEditorRegistry>();
        registry
            .register("pics", "Pics", true, opens, build)
            .unwrap();
    });
    let change = |cx: &mut gpui::VisualTestContext| {
        let data = last_data.borrow().clone().unwrap();
        data.update(cx, |data, cx| data.set_modified(true, cx));
        cx.run_until_parked();
    };
    let taken = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        std::mem::take(&mut *asked.borrow_mut())
    };
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_file(&path, window, cx);
    });
    assert_eq!(modified_marks(&workspace, cx), [false, false]);

    // The editor says it has unsaved changes: the tab shows it. Undo and Redo are its own.
    change(cx);
    assert_eq!(modified_marks(&workspace, cx), [false, true]);
    cx.simulate_keystrokes("cmd-z cmd-shift-z");
    assert_eq!(taken(cx), [EditorRequest::Undo, EditorRequest::Redo]);
    assert_eq!(modified_marks(&workspace, cx), [false, true]);

    // Only the editor can write its data, and only to its file.
    let can = cx.update(|window, cx| {
        let (save, save_as): (&dyn gpui::Action, &dyn gpui::Action) = (&Save, &SaveAs);
        [save, save_as].map(|command| window.is_action_available(command, cx))
    });
    assert_eq!(can, [true, false]);

    // A save that did not work is told, and the changes are still unsaved; one that did
    // leaves none.
    refuses.set(true);
    cx.simulate_keystrokes("cmd-s");
    assert_eq!(taken(cx), [EditorRequest::Save]);
    let (message, detail) = cx.pending_prompt().unwrap();
    assert_eq!(
        (message.as_str(), detail.as_str()),
        ("Could not save a.pic", "the disk is full")
    );
    cx.simulate_prompt_answer("Ok");
    assert_eq!(modified_marks(&workspace, cx), [false, true]);
    refuses.set(false);
    cx.simulate_keystrokes("cmd-s");
    assert_eq!(taken(cx), [EditorRequest::Save]);
    assert_eq!(modified_marks(&workspace, cx), [false, false]);

    // Changed on disk: read again at once without unsaved changes, after asking with them.
    change_on_disk(&path, Some("one"), cx);
    assert_eq!(taken(cx), [EditorRequest::Reload]);
    change(cx);
    change_on_disk(&path, Some("two"), cx);
    assert!(taken(cx).is_empty());
    cx.simulate_prompt_answer("Keep My Changes");
    assert!(taken(cx).is_empty());
    change_on_disk(&path, Some("three"), cx);
    cx.simulate_prompt_answer("Reload from Disk");
    assert_eq!(taken(cx), [EditorRequest::Reload]);
    assert_eq!(modified_marks(&workspace, cx), [false, false]);

    // With unsaved changes the file is not moved to another editor, and closing asks first.
    change(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.reopen_active_file(None, window, cx);
    });
    assert_eq!(tab_kinds(&workspace, cx), ["text", "card a.pic"]);
    cx.simulate_keystrokes("cmd-w");
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("Save");
    assert_eq!(taken(cx), [EditorRequest::Save]);
    assert_eq!(panes_state(&workspace, cx), "[Untitled-1]");
}

#[gpui::test]
fn a_custom_editor_is_told_when_its_file_is_renamed(cx: &mut TestAppContext) {
    use std::{cell::RefCell, rc::Rc};
    let folder = TestFolder::new("editor-moved", &["a.pic"]);
    let (workspace, cx) = open_workspace(cx);
    let told = Rc::new(RefCell::new(Vec::new()));
    let log = told.clone();
    let build = move |path: &std::path::Path,
                      _: Option<&Entity<Document>>,
                      _: &mut Window,
                      cx: &mut App| {
        let (path, focus_handle, log) = (path.to_path_buf(), cx.focus_handle(), log.clone());
        CustomEditorView::new(cx.new(|_| Card { path, focus_handle }), cx)
            .on_moved(move |path, _| log.borrow_mut().push(path.to_path_buf()))
    };
    cx.update(|_, cx| {
        let opens = |path: &std::path::Path| path.extension().is_some_and(|e| e == "pic");
        let registry = cx.default_global::<CustomEditorRegistry>();
        registry
            .register("pics", "Pics", true, opens, build)
            .unwrap();
    });
    let (from, to) = (folder.0.join("a.pic"), folder.0.join("b.pic"));
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_file(&from, window, cx);
        workspace.split_active_tab(Direction::Right, window, cx);
        workspace.move_open_files(&from, &to, cx);
    });
    // Both tabs of the file, each its own view, and the tabs carry the new name.
    assert_eq!(*told.borrow(), [to.clone(), to.clone()]);
    assert_eq!(panes_state(&workspace, cx), "Untitled-1,b.pic | [b.pic]");
    workspace.read_with(cx, |workspace, _| {
        assert_eq!(
            workspace.custom_editor_showing(&to).map(AsRef::as_ref),
            Some("pics")
        );
    });
}

#[gpui::test]
fn a_view_tab_is_opened_retitled_shown_and_closed_by_what_made_it(cx: &mut TestAppContext) {
    let (workspace, cx) = open_workspace(cx);
    let (view, data) = workspace.update_in(cx, |workspace, window, cx| {
        let data = cx.new(|_| CustomEditorData::new(|_, _| gpui::Task::ready(Ok(()))));
        let (path, focus_handle) = ("results".into(), cx.focus_handle());
        let card = cx.new(|_| Card { path, focus_handle });
        let built = CustomEditorView::new(card, cx).with_data(data.clone());
        (workspace.open_view_tab("Results", built, window, cx), data)
    });
    assert_eq!(panes_state(&workspace, cx), "[Untitled-1,Results]");
    assert_eq!(focused_tab(&workspace, cx), Some(1));

    // It is a tab like any other: retitled, left and come back to, in whichever pane.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.set_tab_title(view, "Results (42)", cx);
        workspace.split_active_tab(Direction::Right, window, cx);
    });
    assert_eq!(panes_state(&workspace, cx), "Untitled-1,Results (42) | []");
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.show_tab(view, window, cx)
    });
    assert_eq!(panes_state(&workspace, cx), "[Untitled-1,Results (42)] | ");
    assert_eq!(focused_tab(&workspace, cx), Some(1));

    // With unsaved changes the user is asked before it closes; its maker closes it at once.
    data.update(cx, |data, cx| data.set_modified(true, cx));
    cx.run_until_parked();
    cx.simulate_keystrokes("cmd-w");
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.close_view(view, window, cx)
    });
    assert_eq!(panes_state(&workspace, cx), "[Untitled-1] | ");
}

#[gpui::test]
fn the_files_open_in_a_folder_are_opened_again_with_it(cx: &mut TestAppContext) {
    let folder = TestFolder::new("session", &["a.txt", "b.txt", "c.txt"]);
    let sessions = TestFolder::new("session-store", &[]);
    let (workspace, cx) = open_workspace(cx);
    cx.update(|_, cx| cx.set_global(SessionStore(sessions.0.clone())));
    let open_folder = |workspace: &Entity<Workspace>, cx: &mut gpui::VisualTestContext| {
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_folder(&folder.0, window, cx).unwrap()
        });
        cx.run_until_parked();
    };
    let open = |name: &str, cx: &mut gpui::VisualTestContext| {
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_file(folder.0.join(name), window, cx)
        });
        cx.run_until_parked();
    };
    // What is written down for the folder: the names of the files, and the active one.
    let saved = || {
        let session = xm_project::Session::load(&sessions.0, &folder.0)?;
        let name =
            |tab: &xm_project::SessionTab| tab.file()?.file_name()?.to_str().map(String::from);
        let names: Vec<_> = session.tabs.iter().filter_map(name).collect();
        Some((names.join(", "), session.active))
    };
    let tabs = |workspace: &Entity<Workspace>, cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, cx| {
            let pane = workspace.pane().read(cx);
            let titles = (0..pane.tab_count()).filter_map(|index| pane.title(index));
            let titles: Vec<_> = titles.map(ToString::to_string).collect();
            (titles.join(", "), pane.active_index())
        })
    };

    // Nothing was open the last time, and nothing is written until something opens.
    open_folder(&workspace, cx);
    assert_eq!(saved(), None);
    for name in ["a.txt", "b.txt", "c.txt", "b.txt"] {
        open(name, cx);
    }
    // The untitled tab is not a file: it is not remembered.
    assert_eq!(saved(), Some(("a.txt, b.txt, c.txt".into(), Some(1))));

    // The IDE starts again: another window, the same folder. A file that is gone is not
    // opened, and the user is where they were.
    std::fs::remove_file(folder.0.join("a.txt")).unwrap();
    let (again, cx) = cx.add_window_view(Workspace::new);
    open_folder(&again, cx);
    assert_eq!(tabs(&again, cx), ("b.txt, c.txt".into(), Some(0)));

    // What changes there is written down in turn.
    again.update_in(cx, |workspace, window, cx| {
        let view = workspace.pane().read(cx).view(1).unwrap().entity_id();
        workspace.close_view(view, window, cx);
    });
    cx.run_until_parked();
    assert_eq!(saved(), Some(("b.txt".into(), Some(0))));
}

#[gpui::test]
fn the_bottom_panels_hidden_and_the_one_shown_are_remembered(cx: &mut TestAppContext) {
    let folder = TestFolder::new("session-panels", &["a.txt"]);
    let sessions = TestFolder::new("session-panels-store", &[]);
    let (workspace, cx) = open_workspace(cx);
    cx.update(|_, cx| cx.set_global(SessionStore(sessions.0.clone())));
    let register = |ids: &[&'static str], cx: &mut gpui::VisualTestContext| {
        cx.update(|_, cx| {
            let registry = cx.default_global::<BottomPanelRegistry>();
            for id in ids {
                let build = PlaceholderPanel::build(*id);
                registry
                    .register(*id, *id, xm_icons::Icon::Info, build)
                    .unwrap();
            }
            cx.refresh_windows();
        });
    };
    let open_folder = |workspace: &Entity<Workspace>, cx: &mut gpui::VisualTestContext| {
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_folder(&folder.0, window, cx).unwrap()
        });
    };
    // (the panel shown, the hidden ones)
    let state = |workspace: &Entity<Workspace>, cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        workspace.read_with(cx, |workspace, _| {
            let hidden = workspace.hidden_bottom_panels.iter();
            let mut hidden: Vec<String> = hidden.map(|id| id.to_string()).collect();
            hidden.sort();
            let active = workspace.active_bottom_panel().map(|id| id.to_string());
            (active, hidden)
        })
    };
    let saved = || {
        let session = xm_project::Session::load(&sessions.0, &folder.0)?;
        Some((session.bottom_panel, session.hidden_bottom_panels))
    };
    let panels = |active: &str, hidden: &[&str]| {
        let hidden = hidden.iter().map(|id| (*id).to_owned()).collect();
        (Some(active.to_owned()), hidden)
    };

    // Choosing a panel and hiding one are written down with the folder.
    register(&["output", "problems", "terminal"], cx);
    open_folder(&workspace, cx);
    assert_eq!(state(&workspace, cx), panels("output", &[]));
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.select_bottom_panel(&"terminal".into(), cx);
        workspace.hide_bottom_panel(&"output".into(), window, cx);
    });
    assert_eq!(state(&workspace, cx), panels("terminal", &["output"]));
    assert_eq!(saved(), Some(panels("terminal", &["output"])));

    // The IDE starts again, and the terminal is a plugin's that is not loaded yet: the
    // first panel that is not hidden is shown meanwhile, and that is not what is kept.
    cx.update(|_, cx| {
        let registry = cx.default_global::<BottomPanelRegistry>();
        assert!(registry.unregister("terminal") && registry.unregister("output"));
    });
    let (again, cx) = cx.add_window_view(Workspace::new);
    open_folder(&again, cx);
    assert_eq!(state(&again, cx), panels("problems", &["output"]));
    again.update_in(cx, |workspace, window, cx| {
        workspace.open_file(folder.0.join("a.txt"), window, cx)
    });
    cx.run_until_parked();
    assert_eq!(saved(), Some(panels("terminal", &["output"])));
    // They arrive: the one hidden is still hidden, the one shown is shown again.
    register(&["output", "terminal"], cx);
    assert_eq!(state(&again, cx), panels("terminal", &["output"]));

    // Shown again by its command, a panel is no longer written down as hidden.
    again.update_in(cx, |workspace, window, cx| {
        workspace.show_bottom_panel(&"output".into(), window, cx);
    });
    assert_eq!(saved(), Some(panels("output", &[])));
}

#[gpui::test]
fn a_view_tab_with_a_state_is_remembered_and_handed_back_to_its_owner(cx: &mut TestAppContext) {
    use std::{cell::RefCell, rc::Rc};
    let folder = TestFolder::new("view-session", &["a.txt"]);
    let sessions = TestFolder::new("view-session-store", &[]);
    let (workspace, cx) = open_workspace(cx);
    cx.update(|_, cx| cx.set_global(SessionStore(sessions.0.clone())));
    let open_folder = |workspace: &Entity<Workspace>, cx: &mut gpui::VisualTestContext| {
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_folder(&folder.0, window, cx).unwrap()
        });
        cx.run_until_parked();
    };
    let saved = || xm_project::Session::load(&sessions.0, &folder.0).map(|session| session.tabs);
    let results = |state: &str| xm_project::SessionTab::View {
        owner: "sql".into(),
        title: "Results".into(),
        state: state.into(),
    };

    // A view tab is not remembered until it has a state, and no longer once that is taken
    // away or the tab is closed.
    open_folder(&workspace, cx);
    let view = workspace.update_in(cx, |workspace, window, cx| {
        let (path, focus_handle) = ("results".into(), cx.focus_handle());
        let card = cx.new(|_| Card { path, focus_handle });
        let built = CustomEditorView::new(card, cx);
        workspace.open_view_tab("Results", built, window, cx)
    });
    cx.run_until_parked();
    assert_eq!(saved(), None);
    let set = |state: Option<&str>, cx: &mut gpui::VisualTestContext| {
        let state = state.map(|state| ("sql".to_owned(), state.to_owned()));
        workspace.update(cx, |workspace, cx| {
            workspace.set_view_tab_state(view, state, cx)
        });
    };
    set(Some("select 1"), cx);
    assert_eq!(saved(), Some(vec![results("select 1")]));
    set(None, cx);
    assert_eq!(saved(), Some(vec![]));
    set(Some("select 2"), cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_file(folder.0.join("a.txt"), window, cx);
    });
    cx.run_until_parked();
    assert_eq!(saved().map(|tabs| tabs.len()), Some(2));

    // The folder is opened again: the tab waits for its owner, which may come later, and
    // is handed to it once, with whether the user was in it.
    let (again, cx) = cx.add_window_view(Workspace::new);
    open_folder(&again, cx);
    again.update_in(cx, |workspace, window, cx| {
        workspace.open_untitled_tab(window, cx)
    });
    cx.run_until_parked();
    assert_eq!(saved().map(|tabs| tabs.len()), Some(2));
    let handed = Rc::new(RefCell::new(Vec::new()));
    let taken = handed.clone();
    cx.update(|_, cx| {
        let restorers = cx.default_global::<ViewTabRestorers>();
        restorers.register("other", |_, _, _, _| unreachable!());
        restorers.register("sql", move |saved, _, _, _| taken.borrow_mut().push(saved));
    });
    cx.run_until_parked();
    cx.update(|_, cx| cx.default_global::<ViewTabRestorers>().unregister("other"));
    cx.run_until_parked();
    let expected = SavedView {
        owner: "sql".into(),
        title: "Results".into(),
        state: "select 2".into(),
        active: false,
    };
    assert_eq!(*handed.borrow(), [expected]);

    // With the owner already there, it is handed over as the folder opens.
    set(Some("select 3"), cx);
    let (third, cx) = cx.add_window_view(Workspace::new);
    open_folder(&third, cx);
    let states: Vec<_> = handed
        .borrow()
        .iter()
        .map(|saved| saved.state.clone())
        .collect();
    assert_eq!(states, ["select 2", "select 3"]);
}

/// Waits until the project roots of the workspace are `expected`, as (path, owner/kind).
/// The file index lists on a thread of its own and hears from the system when it does.
fn expect_project_roots(
    workspace: &Entity<Workspace>,
    expected: &[(&str, &str)],
    cx: &mut gpui::VisualTestContext,
) {
    let start = std::time::Instant::now();
    let mut roots = Vec::new();
    while start.elapsed() < std::time::Duration::from_secs(10) {
        // What the workspace does every `WATCH_INTERVAL`.
        workspace.update(cx, |workspace, cx| workspace.refresh_project_roots(cx));
        cx.run_until_parked();
        roots = workspace.read_with(cx, |workspace, _| {
            let short = |root: &xm_project::ProjectRoot| {
                (root.path.clone(), format!("{}/{}", root.owner, root.kind))
            };
            workspace.project_roots().iter().map(short).collect()
        });
        let short = roots
            .iter()
            .map(|(path, kind)| (path.as_str(), kind.as_str()));
        if short.eq(expected.iter().copied()) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    panic!("the project roots are {roots:?}");
}

#[gpui::test]
fn project_roots_follow_the_marker_files_and_the_registered_kinds(cx: &mut TestAppContext) {
    let files = [
        ".gitignore",
        "Cargo.toml",
        "backend/Cargo.toml",
        "backend/tools/gen/Cargo.toml",
        "frontend/package.json",
        "frontend/node_modules/left-pad/package.json",
        "docs/readme.md",
    ];
    let folder = TestFolder::new("project-roots", &files);
    std::fs::write(folder.0.join(".gitignore"), "node_modules/\n").unwrap();
    let (workspace, cx) = open_workspace(cx);
    let register = |owner: &'static str, id: &'static str, marker: &'static str| {
        move |_: &mut Window, cx: &mut App| {
            let registry = cx.default_global::<ProjectKindRegistry>();
            let marks = move |name: &str| name == marker;
            registry.register(owner, id, marks).unwrap();
        }
    };
    cx.update(register("rust", "cargo", "Cargo.toml"));
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap();
    });
    // Nested roots too, and the folder itself.
    let cargo = [
        ("", "rust/cargo"),
        ("backend", "rust/cargo"),
        ("backend/tools/gen", "rust/cargo"),
    ];
    expect_project_roots(&workspace, &cargo, cx);

    // Another owner's kind: what git ignores is not searched.
    cx.update(register("web", "npm", "package.json"));
    let both = [cargo[0], cargo[1], cargo[2], ("frontend", "web/npm")];
    expect_project_roots(&workspace, &both, cx);

    // A marker file appears, in a folder that is a root already, and another goes.
    std::fs::write(folder.0.join("backend/package.json"), "").unwrap();
    std::fs::remove_file(folder.0.join("backend/tools/gen/Cargo.toml")).unwrap();
    let changed = [
        ("", "rust/cargo"),
        ("backend", "rust/cargo"),
        ("backend", "web/npm"),
        ("frontend", "web/npm"),
    ];
    expect_project_roots(&workspace, &changed, cx);

    // An owner goes, with its kinds.
    cx.update(|_, cx| {
        let registry = cx.global_mut::<ProjectKindRegistry>();
        assert!(registry.unregister_owner("rust"));
    });
    let npm = [("backend", "web/npm"), ("frontend", "web/npm")];
    expect_project_roots(&workspace, &npm, cx);

    // Another folder has its own roots, and none of the last one's meanwhile.
    workspace.update_in(cx, |workspace, window, cx| {
        let frontend = folder.0.join("frontend");
        workspace.open_folder(frontend, window, cx).unwrap();
        assert!(workspace.project_roots().is_empty());
    });
    expect_project_roots(&workspace, &[("", "web/npm")], cx);
}

#[gpui::test]
fn a_panel_for_a_kind_of_project_is_shown_only_where_there_is_one(cx: &mut TestAppContext) {
    let plain = TestFolder::new("panel-kinds-none", &["readme.md"]);
    let rust = TestFolder::new("panel-kinds-cargo", &["tools/gen/Cargo.toml"]);
    let (workspace, cx) = open_workspace(cx);
    cx.update(|_, cx| {
        let kinds = cx.default_global::<ProjectKindRegistry>();
        for owner in ["rust", "other"] {
            let marker = format!("{}.toml", if owner == "rust" { "Cargo" } else { "Other" });
            let marks = move |name: &str| name == marker;
            kinds.register(owner, "cargo", marks).unwrap();
        }
        let keyboard = |_, _: &mut Window, cx: &mut App| -> AnyView {
            cx.new(|cx| KeyboardPanel(cx.focus_handle())).into()
        };
        for dock in ["side", "secondary", "bottom"] {
            let registry: &mut SidePanelRegistry = match dock {
                "side" => cx.default_global::<SidePanelRegistry>(),
                "secondary" => cx.default_global::<SecondarySidePanelRegistry>(),
                _ => cx.default_global::<BottomPanelRegistry>(),
            };
            let info = xm_icons::Icon::Info;
            // Another owner's kind has the same id, and no project in either folder.
            for owner in ["rust", "other"] {
                let id = format!("{owner}-{dock}");
                registry
                    .register(id.clone(), id.clone(), info, keyboard)
                    .unwrap();
                let projects = PanelProjects {
                    owner: owner.into(),
                    kinds: vec!["npm".into(), "cargo".into()],
                };
                assert!(registry.set_projects(&id, projects));
            }
        }
        let bottom = cx.default_global::<BottomPanelRegistry>();
        let build = PlaceholderPanel::build("log");
        let info = xm_icons::Icon::Info;
        bottom.register("log", "log", info, build).unwrap();
        cx.refresh_windows();
    });
    // The panels with a kind that a window shows, and whether the palette has the command.
    let here = |workspace: &Workspace, cx: &App| {
        let docks = [PanelDock::Side, PanelDock::Secondary, PanelDock::Bottom];
        let panels = docks.map(|dock| workspace.panels_here(dock, cx));
        let panels = panels.into_iter().flatten();
        let of_kinds = panels.filter(|panel| panel.projects.is_some());
        let ids: Vec<String> = of_kinds.map(|panel| panel.id.to_string()).collect();
        let left_out = workspace.commands_left_out(cx);
        let command = "workspace.show_bottom_panel.rust-bottom";
        (ids, !left_out.iter().any(|id| id.as_ref() == command))
    };
    let all = ["rust-side", "rust-secondary", "rust-bottom"].map(str::to_owned);
    let all = (all.to_vec(), true);
    let none = (Vec::new(), false);
    let drawn = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        let secondary = workspace.read_with(cx, |it, _| it.is_secondary_dock_shown());
        let side = cx.debug_bounds("rail-entry-rust-side").is_some();
        let bottom = cx.debug_bounds("dock-tab-rust-bottom").is_some();
        [side, secondary, bottom]
    };

    // No folder, and a folder without such a project.
    assert_eq!(workspace.read_with(cx, here), none);
    assert_eq!(drawn(cx), [false; 3]);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&plain.0, window, cx).unwrap();
        // What its command does from a key: nothing.
        workspace.show_bottom_panel(&"rust-bottom".into(), window, cx);
    });
    expect_project_roots(&workspace, &[], cx);
    assert_eq!(workspace.read_with(cx, here), none);
    assert_eq!(drawn(cx), [false; 3]);
    let bottom = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |it, _| it.active_bottom_panel().cloned())
    };
    assert_eq!(bottom(cx), Some("log".into()));
    cx.simulate_keystrokes("cmd-shift-p");
    cx.simulate_input("show rust-bottom");
    cx.simulate_keystrokes("enter escape");
    assert_eq!(bottom(cx), Some("log".into()));

    // Another window, with such a project: each has its own.
    let other = cx.update(|_, cx| {
        let open = |window: &mut Window, cx: &mut App| cx.new(|cx| Workspace::new(window, cx));
        cx.open_window(Default::default(), open).unwrap()
    });
    let other = other.root(cx).unwrap();
    let mut other_cx = gpui::VisualTestContext::from_window(
        cx.windows()
            .into_iter()
            .find(|it| *it != cx.window_handle())
            .unwrap(),
        cx,
    );
    other.update_in(&mut other_cx, |workspace, window, cx| {
        workspace.open_folder(&rust.0, window, cx).unwrap();
    });
    expect_project_roots(&other, &[("tools/gen", "rust/cargo")], &mut other_cx);
    assert_eq!(other.read_with(cx, here), all);
    assert_eq!(workspace.read_with(cx, here), none);

    // The project is created in the folder that is open.
    std::fs::write(plain.0.join("Cargo.toml"), "").unwrap();
    expect_project_roots(&workspace, &[("", "rust/cargo")], cx);
    assert_eq!(workspace.read_with(cx, here), all);
    assert_eq!(drawn(cx), [true; 3]);
    cx.simulate_keystrokes("cmd-shift-p");
    cx.simulate_input("show rust-bottom");
    cx.simulate_keystrokes("enter");
    assert_eq!(bottom(cx), Some("rust-bottom".into()));

    // And goes, while its panel is on screen and has the keyboard: another takes its place,
    // and the keyboard goes to the active tab.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.select_panel(&"rust-side".into(), cx);
        let view = workspace.active_panel_view(window, cx).unwrap();
        let view = view.downcast::<KeyboardPanel>().unwrap();
        view.read(cx).0.focus(window);
    });
    cx.run_until_parked();
    let in_tab = |cx: &mut gpui::VisualTestContext| {
        workspace.update_in(cx, |workspace, window, cx| {
            workspace
                .area
                .pane
                .read(cx)
                .focus_target()
                .is_focused(window)
        })
    };
    assert!(!in_tab(cx));
    std::fs::remove_file(plain.0.join("Cargo.toml")).unwrap();
    expect_project_roots(&workspace, &[], cx);
    // Not `drawn`: GPUI keeps the bounds of what it no longer draws.
    assert_eq!(workspace.read_with(cx, here), none);
    assert!(!workspace.read_with(cx, |it, _| it.is_secondary_dock_shown()));
    assert_eq!(bottom(cx), Some("log".into()));
    let side = workspace.read_with(cx, |it, _| it.active_panel().cloned());
    assert!(side.is_some_and(|id| id != "rust-side"));
    assert!(in_tab(cx));
    assert_eq!(other.read_with(cx, here), all);
}

#[gpui::test]
fn the_owner_of_a_project_is_told_once_when_no_window_has_it(cx: &mut TestAppContext) {
    let both = TestFolder::new("closed-projects", &["Cargo.toml", "web/Cargo.toml"]);
    let plain = TestFolder::new("closed-projects-none", &["readme.md"]);
    let folder = |workspace: &Workspace| {
        let project = workspace.project.as_ref().unwrap();
        project.entry(project.root()).path().to_path_buf()
    };
    let (first, cx) = open_workspace(cx);
    let told = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let told_to = told.clone();
    cx.update(|_, cx| {
        let kinds = cx.default_global::<ProjectKindRegistry>();
        let marks = |name: &str| name == "Cargo.toml";
        kinds.register("rust", "cargo", marks).unwrap();
        // Nobody is told of the projects of this one.
        kinds.register("other", "cargo", marks).unwrap();
        let open = cx.default_global::<OpenProjects>();
        open.on_closed("rust", move |root, kind, _| {
            told_to
                .borrow_mut()
                .push((root.to_path_buf(), kind.to_owned()));
        });
    });
    let take = || std::mem::take(&mut *told.borrow_mut());
    let closed = |path: std::path::PathBuf| (path, "cargo".to_owned());

    // The same folder in two windows.
    let second = cx.update(|_, cx| {
        let build = |window: &mut Window, cx: &mut App| cx.new(|cx| Workspace::new(window, cx));
        cx.open_window(Default::default(), build).unwrap()
    });
    let mut second_cx = gpui::VisualTestContext::from_window(second.into(), cx);
    let second = second.root(cx).unwrap();
    let all = [
        ("", "rust/cargo"),
        ("", "other/cargo"),
        ("web", "rust/cargo"),
        ("web", "other/cargo"),
    ];
    first.update_in(cx, |it, window, cx| {
        it.open_folder(&both.0, window, cx).unwrap();
    });
    second.update_in(&mut second_cx, |it, window, cx| {
        it.open_folder(&both.0, window, cx).unwrap();
    });
    expect_project_roots(&first, &all, cx);
    expect_project_roots(&second, &all, &mut second_cx);
    let root = first.read_with(cx, |it, _| folder(it));
    assert_eq!(take(), []);

    // Its marker goes: told when the last window has seen it, and not again.
    std::fs::remove_file(both.0.join("web/Cargo.toml")).unwrap();
    expect_project_roots(&first, &all[..2], cx);
    assert_eq!(take(), []);
    expect_project_roots(&second, &all[..2], &mut second_cx);
    assert_eq!(take(), [closed(root.join("web"))]);

    // One window opens another folder: the other one still has the project.
    first.update_in(cx, |it, window, cx| {
        it.open_folder(&plain.0, window, cx).unwrap();
    });
    expect_project_roots(&first, &[], cx);
    assert_eq!(take(), []);
    // The last one closes.
    let closes = second.update_in(&mut second_cx, |it, window, cx| {
        it.window_should_close(window, cx)
    });
    assert!(closes);
    assert_eq!(take(), [closed(root.clone())]);

    // It comes back, and goes with the folder; an owner that is gone is not told.
    for told in [vec![closed(root)], Vec::new()] {
        first.update_in(cx, |it, window, cx| {
            it.open_folder(&both.0, window, cx).unwrap();
        });
        expect_project_roots(&first, &all[..2], cx);
        assert_eq!(take(), []);
        if told.is_empty() {
            cx.update(|_, cx| cx.default_global::<OpenProjects>().unregister_owner("rust"));
        }
        first.update_in(cx, |it, window, cx| {
            it.open_folder(&plain.0, window, cx).unwrap();
        });
        assert_eq!(take(), told);
    }
}

/// A program another crate has for its tests, built into the target folder this test was
/// built in, where most of it is built already.
fn fake_program(package: &str, name: &str) -> std::path::PathBuf {
    // This test is `<target>/debug/deps/xm_workspace-<hash>`.
    let test = std::env::current_exe().unwrap();
    let debug = test.parent().and_then(|deps| deps.parent()).unwrap();
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let output = std::process::Command::new(cargo)
        .args(["build", "--locked", "-p", package])
        .args(["--bin", name, "--target-dir"])
        .arg(debug.parent().unwrap())
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("cargo runs");
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "building {name}: {errors}");
    debug.join(format!("{name}{}", std::env::consts::EXE_SUFFIX))
}

/// The fake language server of `xm_lsp`, built once per test run.
fn fake_language_server() -> &'static std::path::Path {
    static PROGRAM: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
    PROGRAM.get_or_init(|| fake_program("xm_lsp", "xm-lsp-fake-server"))
}

/// The fake debug adapter of `xm_dap`, built once per test run.
fn fake_debug_adapter() -> &'static std::path::Path {
    static PROGRAM: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
    PROGRAM.get_or_init(|| fake_program("xm_dap", "xm-dap-fake-adapter"))
}

/// Declares the kind of project `cards/deck` (a folder with a `cards.toml`), the language
/// `card` (`*.card`) and the fake language server for them, started with `args`.
fn declare_card_server(args: &[String], cx: &mut App) {
    declare_card_server_with(args, None, cx);
}

fn declare_card_server_with(args: &[String], settings: Option<serde_json::Value>, cx: &mut App) {
    let kinds = cx.default_global::<ProjectKindRegistry>();
    let marks = |name: &str| name == "cards.toml";
    kinds.register("cards", "deck", marks).unwrap();
    let languages = cx.default_global::<LanguageIdRegistry>();
    languages.register("cards", "card", |name| name.ends_with(".card").then_some(5));
    let server = DeclaredLanguageServer {
        owner: "cards".into(),
        owner_name: "Cards".into(),
        id: "card-ls".into(),
        languages: vec!["card".into()],
        projects: vec!["deck".into()],
        program: fake_language_server().to_string_lossy().into_owned(),
        args: args.to_vec(),
        settings,
    };
    cx.default_global::<LanguageServerRegistry>()
        .register(server);
}

/// What a server given `settings`, which asks for them, writes down until it is told of a
/// document and has had `answers` answers: these, and what it was told.
fn settings_log(
    name: &str,
    settings: Option<serde_json::Value>,
    answers: usize,
    cx: &mut TestAppContext,
) -> (Vec<serde_json::Value>, Vec<serde_json::Value>) {
    use serde_json::Value;

    let folder = TestFolder::new(name, &["app/cards.toml", "app/a.card"]);
    let log_folder = TestFolder::new(&format!("{name}-log"), &["log"]);
    let log = log_folder.0.join("log");
    let args = [
        "--ask-settings".to_owned(),
        format!("--log={}", log.display()),
    ];
    let (workspace, cx) = open_workspace(cx);
    cx.update(|_, cx| declare_card_server_with(&args, settings, cx));
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap();
        workspace.open_file(folder.0.join("app/a.card"), window, cx);
    });
    expect_project_roots(&workspace, &[("app", "cards/deck")], cx);
    let lines = || -> Vec<Value> {
        let log = std::fs::read_to_string(&log).unwrap_or_default();
        let lines = log.lines().map(|line| serde_json::from_str(line).unwrap());
        lines.collect()
    };
    let is_answer = |line: &Value| line.get("answered").is_some();
    wait_until(&workspace, "the answers", cx, &|_| {
        let lines = lines();
        lines.iter().filter(|line| is_answer(line)).count() == answers
            && lines
                .iter()
                .any(|line| line["method"] == "textDocument/didOpen")
    });
    lines().into_iter().partition(is_answer)
}

#[gpui::test]
fn a_language_server_is_told_its_settings_and_answered_when_it_asks(cx: &mut TestAppContext) {
    use serde_json::json;

    let settings = json!({"cards": {"size": 3}, "other": true});
    let (answers, told) = settings_log("settings", Some(settings.clone()), 2, cx);
    let answer = json!([3, {"size": 3}, null, settings]);
    let answer = json!({"answered": answer, "offered": true});
    assert_eq!(answers, [answer.clone(), answer]);
    // Before any document.
    assert_eq!(told[0]["method"], "workspace/didChangeConfiguration");
    assert_eq!(told[0]["params"], json!({"settings": settings}));
    assert_eq!(told[1]["method"], "textDocument/didOpen");
}

#[gpui::test]
fn a_language_server_is_told_when_its_owner_gives_it_other_settings(cx: &mut TestAppContext) {
    use serde_json::{Value, json};

    let folder = TestFolder::new("given-settings", &["app/cards.toml", "app/a.card"]);
    let log = TestFolder::new("given-settings-log", &["log"]);
    let log = log.0.join("log");
    let args = [format!("--log={}", log.display())];
    let (workspace, cx) = open_workspace(cx);
    let give = |server: &str, root: &str, settings: Option<Value>, cx: &mut App| {
        let root = folder.0.canonicalize().unwrap().join(root);
        cx.default_global::<LanguageServerRegistry>()
            .set_settings("cards", server, &root, settings);
    };
    // Given before the server is started, and for others than it.
    cx.update(|_, cx| {
        declare_card_server_with(&args, Some(json!({"cards": {"size": 3}})), cx);
        give(
            "card-ls",
            "app",
            Some(json!({"cards": {"suit": "cups"}})),
            cx,
        );
        give("card-ls", "", Some(json!({"wrong": "root"})), cx);
        give("other-ls", "app", Some(json!({"wrong": "server"})), cx);
    });
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap();
        workspace.open_file(folder.0.join("app/a.card"), window, cx);
    });
    expect_project_roots(&workspace, &[("app", "cards/deck")], cx);
    // Every settings the servers were told, since the start.
    let told = |count: usize, cx: &mut gpui::VisualTestContext| -> Vec<Value> {
        let all = || -> Vec<Value> {
            let log = std::fs::read_to_string(&log).unwrap_or_default();
            let lines = log
                .lines()
                .map(|line| serde_json::from_str::<Value>(line).unwrap());
            let lines = lines.filter(|it| it["method"] == "workspace/didChangeConfiguration");
            lines.map(|it| it["params"]["settings"].clone()).collect()
        };
        wait_until(&workspace, "the settings", cx, &|_| all().len() >= count);
        all()
    };
    let both = json!({"cards": {"size": 3, "suit": "cups"}});
    assert_eq!(told(1, cx), std::slice::from_ref(&both));

    // Others while it runs; the same again are no news.
    let other = Some(json!({"cards": {"size": 4}}));
    cx.update(|_, cx| give("card-ls", "app", other.clone(), cx));
    let four = json!({"cards": {"size": 4}});
    assert_eq!(told(2, cx), [both.clone(), four.clone()]);
    cx.update(|_, cx| give("card-ls", "app", other, cx));

    // Started again, it is told them from the start.
    let serial = workspace.read_with(cx, |workspace, _| workspace.language_servers[0].serial);
    workspace.update(cx, |workspace, cx| {
        workspace.restart_language_server(serial, cx);
    });
    assert_eq!(told(3, cx), [both.clone(), four.clone(), four.clone()]);

    // Taken away, those of the declaration are left.
    cx.update(|_, cx| give("card-ls", "app", None, cx));
    let own = json!({"cards": {"size": 3}});
    assert_eq!(told(4, cx), [both, four.clone(), four, own]);
}

#[gpui::test]
fn a_language_server_without_settings_is_told_of_none(cx: &mut TestAppContext) {
    use serde_json::json;

    // Nor that it can ask; asking all the same, it is answered that nothing is set.
    let (answers, told) = settings_log("no-settings", None, 1, cx);
    let nothing = json!({"answered": [null, null, null, null], "offered": null});
    assert_eq!(answers, [nothing]);
    assert_eq!(told[0]["method"], "textDocument/didOpen");
}

#[gpui::test]
fn a_language_server_is_told_of_the_documents_routed_to_it(cx: &mut TestAppContext) {
    use serde_json::{Value, json};

    let folder = TestFolder::new("document-sync", &["app/cards.toml", "app/a.card"]);
    let (first, second) = (folder.0.join("app/a.card"), folder.0.join("app/b.card"));
    std::fs::write(&first, "héllo\n").unwrap();
    // What the server is sent about documents, a line each. Not in the project.
    let log = TestFolder::new("document-sync-log", &["log"]);
    let log = log.0.join("log");

    let (workspace, cx) = open_workspace(cx);
    cx.update(|_, cx| declare_card_server(&[format!("--log={}", log.display())], cx));
    // The file is open before there is a server for it.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap();
        workspace.open_file(&first, window, cx);
    });
    expect_project_roots(&workspace, &[("app", "cards/deck")], cx);

    // What the server was told so far, once that is `count` things: (method, params).
    let told = |count: usize, cx: &mut gpui::VisualTestContext| {
        let start = std::time::Instant::now();
        loop {
            // What the workspace does every `WATCH_INTERVAL`.
            workspace.update(cx, |workspace, cx| {
                workspace.refresh_language_servers(cx);
                workspace.sync_documents(cx);
            });
            cx.run_until_parked();
            let lines = std::fs::read_to_string(&log).unwrap();
            let message = |line: &str| {
                let message: Value = serde_json::from_str(line).unwrap();
                let method = message["method"].as_str().unwrap().to_owned();
                (method, message["params"].clone())
            };
            let told: Vec<(String, Value)> = lines.lines().map(message).collect();
            if told.len() >= count {
                assert_eq!(told.len(), count, "{told:?}");
                return told;
            }
            let waited = start.elapsed() < std::time::Duration::from_secs(20);
            assert!(waited, "the server was told {told:?}");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    };
    // Files are named to the server as they are in its root, however they were opened: the
    // system's folder for temporary files is not always spelled the way it really is.
    let real = folder.0.canonicalize().unwrap();
    let uri = |path: &std::path::Path| {
        let path = real.join(path.strip_prefix(&folder.0).unwrap());
        json!(xm_lsp::file_uri(&path).unwrap())
    };
    let place = |character: u32| json!({"line": 0, "character": character});
    let change = |at: u32, text: &str, version: u32| {
        let document = json!({"uri": uri(&first), "version": version});
        let range = json!({"start": place(at), "end": place(at)});
        let changes = json!([{"range": range, "text": text}]);
        json!({"textDocument": document, "contentChanges": changes})
    };
    let opened = |path: &std::path::Path, text: &str| {
        let document = json!({"uri": uri(path), "languageId": "card", "version": 1, "text": text});
        json!({"textDocument": document})
    };
    let named = |path: &std::path::Path| json!({"textDocument": {"uri": uri(path)}});

    // Opened with its text, once the server is ready.
    let mut expected = vec![("textDocument/didOpen".to_owned(), opened(&first, "héllo\n"))];
    assert_eq!(told(1, cx), expected);
    let marks = workspace.read_with(cx, |workspace, cx| workspace.server_marks(cx));
    assert_eq!(marks[0].state, Some(LanguageServerState::Ready));

    // Each edit is told as it is made, with where it is in the server's units (UTF-16:
    // é is one, 😀 two) and the next version.
    cx.simulate_keystrokes("end");
    cx.simulate_input("😀");
    cx.simulate_input("x");
    let changed = "textDocument/didChange".to_owned();
    expected.push((changed.clone(), change(5, "😀", 2)));
    expected.push((changed, change(7, "x", 3)));
    assert_eq!(told(3, cx), expected);

    cx.simulate_keystrokes("cmd-s");
    expected.push(("textDocument/didSave".to_owned(), named(&first)));
    assert_eq!(told(4, cx), expected);
    assert_eq!(std::fs::read_to_string(&first).unwrap(), "héllo😀x\n");

    // Renamed: closed under the old name, opened under the new one as it is now.
    std::fs::rename(&first, &second).unwrap();
    workspace.update(cx, |workspace, cx| {
        workspace.move_open_files(&first, &second, cx)
    });
    expected.push(("textDocument/didClose".to_owned(), named(&first)));
    expected.push((
        "textDocument/didOpen".to_owned(),
        opened(&second, "héllo😀x\n"),
    ));
    assert_eq!(told(6, cx), expected);

    // Its tab closed: closed for the server too.
    cx.simulate_keystrokes("cmd-w");
    expected.push(("textDocument/didClose".to_owned(), named(&second)));
    assert_eq!(told(7, cx), expected);
}

#[gpui::test]
fn diagnostics_are_underlined_follow_edits_and_are_counted(cx: &mut TestAppContext) {
    let folder = TestFolder::new("diagnostics", &["app/cards.toml", "app/a.card"]);
    let file = folder.0.join("app/a.card");
    std::fs::write(&file, "héllo wörld\nsecond line\n").unwrap();
    let (workspace, cx) = open_workspace(cx);
    cx.update(|_, cx| declare_card_server(&["--diagnose".to_owned()], cx));
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap();
        workspace.open_file(&file, window, cx);
    });
    expect_project_roots(&workspace, &[("app", "cards/deck")], cx);

    // The diagnostics of the file as (range, severity, message, source), the underlines of
    // its editor as (range, colour), and the count of errors and warnings, once the count
    // is `counts`.
    type Found = (std::ops::Range<usize>, Severity, String, Option<String>);
    let look = |counts: (usize, usize), cx: &mut gpui::VisualTestContext| {
        let start = std::time::Instant::now();
        loop {
            // What the workspace does every `WATCH_INTERVAL`.
            workspace.update(cx, |workspace, cx| {
                workspace.refresh_language_servers(cx);
                workspace.sync_documents(cx);
            });
            cx.run_until_parked();
            let found = workspace.update(cx, |workspace, cx| {
                let short = |found: Diagnostic| -> Found {
                    let problem = found.problem;
                    (
                        found.range,
                        problem.severity,
                        problem.message,
                        problem.source,
                    )
                };
                let found: Vec<Found> = workspace
                    .diagnostics_of(&file)
                    .into_iter()
                    .map(short)
                    .collect();
                let view = workspace.open_files[0].views[0];
                let editor = workspace.editor_of(view, cx).unwrap();
                let lines = editor.read(cx).underlines().to_vec();
                let lines: Vec<_> = lines
                    .into_iter()
                    .map(|line| (line.range, line.color))
                    .collect();
                (found, lines, workspace.problem_counts())
            });
            if found.2 == counts {
                return (found.0, found.1);
            }
            let waited = start.elapsed() < std::time::Duration::from_secs(20);
            assert!(waited, "the problems are {found:?}");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    };
    let (error, warning) = cx.update(|_, cx| {
        let colors = xm_theme::colors(cx);
        (colors.notification_error, colors.notification_warning)
    });
    let fake = || Some("fake".to_owned());
    let found = |shift: usize| -> Vec<Found> {
        vec![
            // Characters 1 to 3 of the first line: `él`, three bytes.
            (
                1 + shift..4 + shift,
                Severity::Error,
                "an error".into(),
                fake(),
            ),
            (
                14 + shift..16 + shift,
                Severity::Warning,
                "a warning".into(),
                fake(),
            ),
        ]
    };
    let lines = |shift: usize| {
        vec![
            (1 + shift..4 + shift, error),
            (14 + shift..16 + shift, warning),
        ]
    };

    // Nothing is said while there is no server; then the file's own, and those of a file
    // that is not open, which are only counted.
    assert_eq!(
        workspace.read_with(cx, |workspace, _| workspace.problems_status()),
        None
    );
    assert_eq!(look((2, 2), cx), (found(0), lines(0)));
    let status = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, _| workspace.problems_status().unwrap())
    };
    assert_eq!(status(cx), (2, 2));

    // They stay on their text when it moves, at once.
    cx.simulate_input("ab");
    assert_eq!(look((2, 2), cx), (found(2), lines(2)));

    // Diagnostics for a version that is no longer the last are dropped: the server sends
    // some, and then something else, which is how it is known that they have arrived.
    cx.simulate_input("?");
    assert_eq!(look((2, 3), cx), (found(3), lines(3)));

    // None left in the file: the underlines go, and what is counted is the other files'.
    cx.simulate_input("!");
    assert_eq!(look((1, 2), cx), (Vec::new(), Vec::new()));
    assert_eq!(status(cx), (1, 2));
}

/// A workspace with `a.card` and `b.card` open, in that order, and their server, told to be
/// asked for diagnostics and what `arguments` say. With them, the files and its log.
fn open_asked<'a>(
    name: &str,
    arguments: &[&str],
    cx: &'a mut TestAppContext,
) -> (
    TestFolder,
    gpui::Entity<Workspace>,
    [std::path::PathBuf; 2],
    std::path::PathBuf,
    &'a mut gpui::VisualTestContext,
) {
    let folder = TestFolder::new(name, &["app/cards.toml", "app/a.card", "app/b.card"]);
    let files = ["app/a.card", "app/b.card"].map(|file| folder.0.join(file));
    let log = folder.0.join("server.log");
    for file in &files {
        std::fs::write(file, "one\ntwo\n").unwrap();
    }
    let (workspace, cx) = open_workspace(cx);
    let mut says = vec![
        "--ask-diagnostics".to_owned(),
        format!("--log={}", log.display()),
    ];
    says.extend(arguments.iter().map(ToString::to_string));
    cx.update(|_, cx| declare_card_server(&says, cx));
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap();
        for file in &files {
            workspace.open_file(file, window, cx);
        }
    });
    expect_project_roots(&workspace, &[("app", "cards/deck")], cx);
    (folder, workspace, files, log, cx)
}

/// The messages of the problems of `file`, once they are `expected`, which does not take the
/// clock of the editor any further. What they were meanwhile is given back.
fn wait_for_messages(
    workspace: &gpui::Entity<Workspace>,
    file: &std::path::Path,
    expected: &[&str],
    cx: &mut gpui::VisualTestContext,
) -> Vec<Vec<String>> {
    let start = std::time::Instant::now();
    let mut seen: Vec<Vec<String>> = Vec::new();
    loop {
        workspace.update(cx, |workspace, cx| {
            workspace.refresh_language_servers(cx);
            workspace.sync_documents(cx);
        });
        cx.run_until_parked();
        let messages = workspace.read_with(cx, |workspace, _| {
            let found = workspace.diagnostics_of(file).into_iter();
            found.map(|it| it.problem.message).collect::<Vec<_>>()
        });
        if messages == expected {
            return seen;
        }
        if seen.last() != Some(&messages) {
            seen.push(messages);
        }
        let waited = start.elapsed() < std::time::Duration::from_secs(20);
        assert!(waited, "waiting for {expected:?}, there were {seen:?}");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

/// The files the server was asked about so far, by name, and the report it was told is held.
fn asked_about(log: &std::path::Path) -> Vec<(String, Option<String>)> {
    let log = std::fs::read_to_string(log).unwrap_or_default();
    let asked = log.lines().filter_map(|line| {
        let line: serde_json::Value = serde_json::from_str(line).unwrap();
        let params = &line["params"];
        (line["method"] == "textDocument/diagnostic").then(|| {
            assert_eq!(params["identifier"], "fake");
            let uri = params["textDocument"]["uri"].as_str().unwrap();
            let held = params["previousResultId"].as_str().map(str::to_owned);
            (uri.rsplit('/').next().unwrap().to_owned(), held)
        })
    });
    asked.collect()
}

#[gpui::test]
fn a_server_that_waits_is_asked_on_opening_and_when_the_typing_stops(cx: &mut TestAppContext) {
    use crate::asked_diagnostics::TYPING_PAUSE;
    let (_folder, workspace, [a, b], log, cx) = open_asked("asked", &[], cx);
    let at = |version: u32, refresh: u32| format!("version {version}, refresh {refresh}");
    let pause = |cx: &mut gpui::VisualTestContext| {
        cx.executor().advance_clock(TYPING_PAUSE);
        cx.run_until_parked();
    };
    let about = |file: &str| (file.to_owned(), None);
    for file in [&a, &b] {
        wait_for_messages(&workspace, file, &[&at(1, 0), "an error"], cx);
    }
    assert_eq!(asked_about(&log), [about("a.card"), about("b.card")]);

    // Typing: nothing is asked until it stops, and then once. Meanwhile the problems stay on
    // their text. The other file does not depend on this one.
    for _ in 0..3 {
        cx.simulate_input("x");
        cx.executor().advance_clock(TYPING_PAUSE / 2);
        cx.run_until_parked();
    }
    let found = workspace.read_with(cx, |workspace, _| workspace.diagnostics_of(&b));
    let places: Vec<_> = found.iter().map(|it| it.range.clone()).collect();
    // What is typed where one starts is part of it.
    assert_eq!(places, [0..4, 4..6]);
    assert_eq!(found[0].problem.message, at(1, 0));
    pause(cx);
    wait_for_messages(&workspace, &b, &[&at(4, 0), "an error"], cx);
    assert_eq!(asked_about(&log).len(), 3);
    assert_eq!(asked_about(&log)[2], about("b.card"));

    // An answer about a text that is no longer the one there is dropped.
    cx.simulate_input("~");
    pause(cx);
    cx.simulate_input("x");
    pause(cx);
    let seen = wait_for_messages(&workspace, &b, &[&at(6, 0), "an error"], cx);
    let old = at(5, 0);
    assert!(!seen.concat().contains(&old), "{seen:?}");

    // Told to ask again, it is.
    cx.simulate_input("%");
    pause(cx);
    let start = std::time::Instant::now();
    while asked_about(&log).len() < 7 {
        assert!(start.elapsed() < std::time::Duration::from_secs(20));
        std::thread::sleep(std::time::Duration::from_millis(10));
        pause(cx);
    }
    wait_for_messages(&workspace, &b, &[&at(7, 0), "an error"], cx);

    // It asks for a refresh: it is asked about every file, and told what is held of the one
    // that did not change.
    cx.simulate_input("@");
    let start = std::time::Instant::now();
    while asked_about(&log).iter().all(|(_, held)| held.is_none()) {
        assert!(start.elapsed() < std::time::Duration::from_secs(20));
        std::thread::sleep(std::time::Duration::from_millis(10));
        pause(cx);
    }
    wait_for_messages(&workspace, &a, &[&at(1, 1), "an error"], cx);
    wait_for_messages(&workspace, &b, &[&at(8, 1), "an error"], cx);
    assert!(asked_about(&log).contains(&("a.card".to_owned(), Some(at(1, 0)))));

    // Nothing wrong any more; and nothing is kept of a file that is closed.
    cx.simulate_input("!");
    pause(cx);
    wait_for_messages(&workspace, &b, &[], cx);
    let counts = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, _| workspace.problem_counts())
    };
    assert_eq!(counts(cx), (1, 1));
    cx.simulate_keystrokes("cmd-s cmd-w cmd-w");
    wait_for_messages(&workspace, &a, &[], cx);
    assert_eq!(counts(cx), (0, 0));
}

#[gpui::test]
fn files_that_depend_on_a_change_are_asked_about_too(cx: &mut TestAppContext) {
    let (_folder, workspace, [a, b], log, cx) =
        open_asked("asked-between", &["--between-files"], cx);
    for file in [&a, &b] {
        wait_for_messages(&workspace, file, &["version 1, refresh 0", "an error"], cx);
    }
    cx.simulate_input("x");
    cx.executor()
        .advance_clock(crate::asked_diagnostics::TYPING_PAUSE);
    wait_for_messages(&workspace, &b, &["version 2, refresh 0", "an error"], cx);
    let held = Some("version 1, refresh 0".to_owned());
    let expected = [("a.card".to_owned(), held), ("b.card".to_owned(), None)];
    assert_eq!(asked_about(&log)[2..], expected);
    // It said that nothing changed in the other: what is wrong there stays.
    wait_for_messages(&workspace, &a, &["version 1, refresh 0", "an error"], cx);
}

#[gpui::test]
fn what_a_server_both_publishes_and_answers_is_shown_once(cx: &mut TestAppContext) {
    let (_folder, workspace, [a, b], _, cx) = open_asked("asked-twice", &["--diagnose"], cx);
    let all = ["version 1, refresh 0", "an error", "a warning"];
    for file in [&a, &b] {
        wait_for_messages(&workspace, file, &all, cx);
    }
    // Both files, and those beside them that are not open, with an error and a warning.
    let counts = workspace.read_with(cx, |workspace, _| workspace.problem_counts());
    assert_eq!(counts, (4, 6));
    let lines = workspace.read_with(cx, |workspace, cx| {
        let editor = workspace.active_editor(cx).unwrap().read(cx);
        editor.underlines().len()
    });
    assert_eq!(lines, 3);
}

/// Says how the programs of a deck of cards write problems: `file:line:column: message`, the
/// column if they know it.
fn declare_card_problems(cx: &mut App) {
    let line = r"^(?<file>[^ :]+):(?<line>\d+)(:(?<column>\d+))?: (?<message>.+)$";
    cx.default_global::<crate::ProblemPatterns>()
        .register(crate::ProblemPattern {
            owner: "cards".into(),
            projects: vec!["deck".into()],
            source: "check".into(),
            severity: crate::Severity::Error,
            lines: vec![regex::Regex::new(line).unwrap()],
            repeats: false,
        });
}

/// Runs a check that writes `report` in `folder`, for the root `home`, until it ends.
fn run_check(
    workspace: &Entity<Workspace>,
    home: &std::path::Path,
    folder: &str,
    report: &str,
    cx: &mut gpui::VisualTestContext,
) {
    std::fs::write(home.join("report.txt"), report).unwrap();
    let check = RunConfiguration {
        id: "check".into(),
        label: "Check".into(),
        program: "cat".into(),
        args: vec![home.join("report.txt").to_string_lossy().into_owned()],
        cwd: Some(home.join(folder)),
        env: Vec::new(),
        debug: None,
    };
    cx.update(|_, cx| {
        let all = cx.default_global::<RunConfigurations>();
        all.add_root("acme", home);
        assert!(all.set("acme", home, vec![check]));
    });
    let start = |workspace: &mut Workspace, cx: &mut gpui::Context<Workspace>| {
        workspace.start_run("acme", home, "check", cx)
    };
    assert!(workspace.update(cx, start));
    let started = std::time::Instant::now();
    let running = |workspace: &Workspace| {
        workspace.run_status("acme", home, "check") == Some(&RunStatus::Running)
    };
    while workspace.read_with(cx, |workspace, _| running(workspace)) {
        assert!(started.elapsed() < std::time::Duration::from_secs(20));
        std::thread::sleep(std::time::Duration::from_millis(5));
        cx.run_until_parked();
    }
}

/// Every problem of the window: its file from `home`, its line from one and what it says.
fn all_problems(
    workspace: &Entity<Workspace>,
    home: &std::path::Path,
    cx: &mut gpui::VisualTestContext,
) -> Vec<String> {
    workspace.read_with(cx, |workspace, _| {
        let mut all = Vec::new();
        for (path, problems) in workspace.problems() {
            let path = path.strip_prefix(home).unwrap_or(path).display();
            for it in problems {
                let line = it.start().line + 1;
                all.push(format!("{path} {line} {}", it.problem.message));
            }
        }
        all
    })
}

#[gpui::test]
fn what_a_run_writes_as_problems_is_listed_until_it_runs_again(cx: &mut TestAppContext) {
    let files = ["app/cards.toml", "app/a.card", "app/sub/b.card", "c.card"];
    let folder = TestFolder::new("run-problems", &files);
    let home = folder.0.canonicalize().unwrap();
    let a = folder.0.join("app/a.card");
    std::fs::write(&a, "one two\n  three\n").unwrap();
    let (workspace, cx) = open_workspace(cx);
    cx.update(|_, cx| {
        declare_card_server(&[], cx);
        declare_card_problems(cx);
    });
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap();
        workspace.open_file(&a, window, cx);
    });
    expect_project_roots(&workspace, &[("app", "cards/deck")], cx);

    // From a folder inside the project, a file can be named from a folder above. What is said
    // twice is listed once, and what is of no file is not.
    let report = "a.card:1:5: torn\nb.card:7: lost\na.card:1:5: torn\nnone.card:1:1: gone\n\
                  a.card:2: bent\ndone\n";
    run_check(&workspace, &home, "app/sub", report, cx);
    let listed = [
        "app/a.card 1 torn",
        "app/a.card 2 bent",
        "app/sub/b.card 7 lost",
    ];
    assert_eq!(all_problems(&workspace, &home, cx), listed);
    let counts = workspace.read_with(cx, |workspace, _| workspace.problem_counts());
    assert_eq!(counts, (3, 0));

    // In the open file they are the word and the line, underlined, and follow its text.
    let ranges = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, cx| {
            let found = workspace.diagnostics_of(&a);
            let ranges: Vec<_> = found.into_iter().map(|it| it.range).collect();
            let editor = workspace.active_editor(cx).unwrap().read(cx);
            assert_eq!(editor.underlines().len(), ranges.len());
            ranges
        })
    };
    assert_eq!(ranges(cx), [4..7, 10..15]);
    cx.simulate_input("x");
    cx.simulate_keystrokes("enter");
    assert_eq!(ranges(cx), [6..9, 12..17]);
    let moved = [
        "app/a.card 2 torn",
        "app/a.card 3 bent",
        "app/sub/b.card 7 lost",
    ];
    assert_eq!(all_problems(&workspace, &home, cx), moved);

    // Run again, only what it writes now is there; out of the project it is not read.
    run_check(&workspace, &home, "app", "a.card:3:3: bent\n", cx);
    assert_eq!(all_problems(&workspace, &home, cx), ["app/a.card 3 bent"]);
    assert_eq!(ranges(cx).len(), 1);
    run_check(&workspace, &home, "", "c.card:1:1: torn\n", cx);
    assert!(all_problems(&workspace, &home, cx).is_empty());
    assert!(ranges(cx).is_empty());

    // They go with the folder.
    run_check(&workspace, &home, "app", "a.card:3:3: bent\n", cx);
    assert_eq!(all_problems(&workspace, &home, cx).len(), 1);
    let other = TestFolder::new("run-problems-other", &["x.txt"]);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&other.0, window, cx).unwrap();
        assert!(workspace.runs().next().is_none() && workspace.problems().is_empty());
    });
}

#[gpui::test]
fn a_problem_of_a_run_that_a_language_server_says_too_is_listed_once(cx: &mut TestAppContext) {
    let folder = TestFolder::new("run-twice", &["app/cards.toml", "app/a.card", "app/b.card"]);
    let home = folder.0.canonicalize().unwrap();
    let a = folder.0.join("app/a.card");
    for file in ["app/a.card", "app/b.card"] {
        std::fs::write(home.join(file), "one\ntwo\n").unwrap();
    }
    let (workspace, cx) = open_workspace(cx);
    cx.update(|_, cx| {
        declare_card_server(&["--diagnose".to_owned()], cx);
        declare_card_problems(cx);
    });
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap();
        workspace.open_file(&a, window, cx);
    });
    expect_project_roots(&workspace, &[("app", "cards/deck")], cx);
    wait_for_messages(&workspace, &a, &["an error", "a warning"], cx);
    let before = all_problems(&workspace, &home, cx);

    // One the server says too, with its column and without it, and one it does not.
    let report = "a.card:1:2: an error\na.card:1: an error\na.card:1:2: another\n";
    run_check(&workspace, &home, "app", report, cx);
    let after = all_problems(&workspace, &home, cx);
    let more: Vec<_> = after.iter().filter(|it| !before.contains(it)).collect();
    assert_eq!(more, ["app/a.card 1 another"]);
    assert_eq!(after.len(), before.len() + 1);
    // They stay one when the text moves.
    cx.simulate_input("x");
    assert_eq!(all_problems(&workspace, &home, cx).len(), after.len());
    let shown = workspace.read_with(cx, |workspace, _| workspace.diagnostics_of(&a).len());
    assert_eq!(shown, 3);

    // The panel has them in the order of the text, whoever says them.
    run_check(&workspace, &home, "app", "a.card:2:1: last\n", cx);
    workspace.read_with(cx, |workspace, _| {
        let problems = workspace.problems();
        let mut errors: Vec<_> = problems[&*home.join("app/a.card")].iter().collect();
        errors.retain(|it| it.problem.severity == crate::Severity::Error);
        errors.sort_by_key(|it| it.order());
        let said: Vec<_> = errors.iter().map(|it| &*it.problem.message).collect();
        assert_eq!(said, ["an error", "last"]);
    });
}

#[gpui::test]
fn the_problems_of_a_file_are_kept_whole_whether_it_is_open_or_not(cx: &mut TestAppContext) {
    let files = ["app/cards.toml", "app/a.card", "app/quiet.card"];
    let folder = TestFolder::new("problems-kept", &files);
    let (first, quiet) = (folder.0.join("app/a.card"), folder.0.join("app/quiet.card"));
    std::fs::write(&quiet, "héllo\nwörld\n").unwrap();
    let real_quiet = folder.0.canonicalize().unwrap().join("app/quiet.card");
    let (workspace, cx) = open_workspace(cx);
    cx.update(|_, cx| declare_card_server(&["--diagnose-beside".to_owned()], cx));
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap();
        workspace.open_file(&first, window, cx);
    });
    expect_project_roots(&workspace, &[("app", "cards/deck")], cx);

    // What the workspace does every `WATCH_INTERVAL`.
    let tick = |cx: &mut gpui::VisualTestContext| {
        workspace.update(cx, |workspace, cx| {
            workspace.refresh_language_servers(cx);
            workspace.sync_documents(cx);
        });
        cx.run_until_parked();
    };
    let wait_for_problems = |cx: &mut gpui::VisualTestContext| {
        let start = std::time::Instant::now();
        while workspace.read_with(cx, |workspace, _| workspace.problem_counts()) != (1, 1) {
            let waited = start.elapsed() < std::time::Duration::from_secs(20);
            assert!(waited, "timed out waiting for the problems");
            std::thread::sleep(std::time::Duration::from_millis(10));
            tick(cx);
        }
    };
    // Each problem listed: its file, its message and the line and character it starts at.
    let listed = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, _| {
            let mut listed = Vec::new();
            for (path, problems) in workspace.problems() {
                for it in problems {
                    let (start, message) = (it.start(), it.problem.message.clone());
                    let place = (start.line, start.character);
                    listed.push((path.to_path_buf(), message, place));
                }
            }
            listed
        })
    };
    let expected = |error: (u32, u32), warning: (u32, u32)| {
        vec![
            (real_quiet.clone(), "an error".to_owned(), error),
            (real_quiet.clone(), "a warning".to_owned(), warning),
        ]
    };

    // Of a file that is not open: where the server says, with all it says.
    wait_for_problems(cx);
    assert_eq!(listed(cx), expected((1, 0), (90, 5)));
    let whole = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, _| {
            let problems = workspace.problems();
            problems.values().next().unwrap()[0].problem.clone()
        })
    };
    let problem = whole(cx);
    assert_eq!(problem.severity, Severity::Error);
    assert_eq!(problem.source.as_deref(), Some("fake"));
    assert_eq!(problem.code.as_deref(), Some("308"));
    let link = Some("https://example.com/308");
    assert_eq!(problem.code_link.as_deref(), link);
    let unnecessary = xm_lsp::lsp_types::DiagnosticTag::UNNECESSARY;
    assert_eq!(problem.tags, std::slice::from_ref(&unnecessary));
    assert_eq!(problem.related[1].message, "because of this");

    // Opened: underlined with what is known, for the server says nothing more. The one past
    // the end of the text is listed at its end, with nothing there to underline.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_file(&quiet, window, cx);
    });
    tick(cx);
    let underlined = |cx: &mut gpui::VisualTestContext| {
        workspace.update(cx, |workspace, cx| {
            let mut files = workspace.open_files.iter();
            let view = files.find(|file| file.path == quiet).unwrap().views[0];
            let editor = workspace.editor_of(view, cx).unwrap();
            let lines = editor.read(cx).underlines().to_vec();
            lines.into_iter().map(|it| it.range).collect::<Vec<_>>()
        })
    };
    assert_eq!(underlined(cx), vec![7..10]);
    assert_eq!(listed(cx), expected((1, 0), (2, 0)));
    assert_eq!(whole(cx), problem);

    // It is about code that is not needed, so that is faded as well as underlined.
    let faded_and_struck = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, cx| {
            let editor = workspace.active_editor(cx).unwrap().read(cx);
            (editor.faded().to_vec(), editor.struck().to_vec())
        })
    };
    let code = std::ops::Range { start: 7, end: 10 };
    assert_eq!(faded_and_struck(cx), (vec![code.clone()], vec![]));
    // A hint is shown by its tag alone. Deprecated code is struck through.
    let rate = |severity, tag, cx: &mut gpui::VisualTestContext| {
        workspace.update(cx, |workspace, cx| {
            let mut open = workspace.language_servers[0].documents.iter_mut();
            let open = open.find(|open| open.path == quiet).unwrap();
            let problem = &mut open.diagnostics[0].problem;
            (problem.severity, problem.tags) = (severity, vec![tag]);
            workspace.underline_diagnostics(cx);
        })
    };
    let deprecated = xm_lsp::lsp_types::DiagnosticTag::DEPRECATED;
    rate(Severity::Hint, unnecessary.clone(), cx);
    assert!(underlined(cx).is_empty());
    assert_eq!(faded_and_struck(cx), (vec![code.clone()], vec![]));
    rate(Severity::Warning, deprecated, cx);
    assert_eq!(underlined(cx), vec![code.clone()]);
    assert_eq!(faded_and_struck(cx), (vec![], vec![code]));
    rate(Severity::Error, unnecessary, cx);

    // Edited, saved and closed: they stay with the file, where the edit took them.
    cx.simulate_keystrokes("cmd-up");
    cx.simulate_input("ab\n");
    tick(cx);
    assert_eq!(faded_and_struck(cx).0, underlined(cx));
    assert_eq!(underlined(cx)[0].start, 10);
    cx.simulate_keystrokes("cmd-s cmd-w");
    tick(cx);
    let open = workspace.read_with(cx, |workspace, _| workspace.open_files.len());
    assert_eq!(open, 1);
    assert_eq!(listed(cx), expected((2, 0), (3, 0)));
    assert_eq!(whole(cx), problem);

    // Stopped, the server has none; started again, it has what it says then.
    let serial = workspace.read_with(cx, |workspace, _| workspace.language_servers[0].serial);
    workspace.update(cx, |workspace, cx| {
        workspace.stop_language_server(serial, cx)
    });
    assert_eq!(listed(cx), []);
    workspace.update(cx, |workspace, cx| {
        workspace.restart_language_server(serial, cx)
    });
    wait_for_problems(cx);

    // Its project is gone, and the server and its problems with it.
    std::fs::remove_file(folder.0.join("app/cards.toml")).unwrap();
    expect_project_roots(&workspace, &[], cx);
    tick(cx);
    assert_eq!(listed(cx), []);
}

#[gpui::test]
fn problems_in_a_file_its_server_was_not_told_of_are_shown_in_its_tab(cx: &mut TestAppContext) {
    let folder = TestFolder::new("problems-untold", &["app/cards.toml", "app/a.card"]);
    let (card, deck) = (folder.0.join("app/a.card"), folder.0.join("app/cards.toml"));
    std::fs::write(&deck, "[deck]\nkey = 1\n").unwrap();
    let real_deck = folder.0.canonicalize().unwrap().join("app/cards.toml");
    let (workspace, cx) = open_workspace(cx);
    cx.update(|_, cx| declare_card_server(&["--diagnose-project".to_owned()], cx));
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap();
        workspace.open_file(&card, window, cx);
        workspace.open_file(&deck, window, cx);
    });
    expect_project_roots(&workspace, &[("app", "cards/deck")], cx);

    let underlined = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, cx| {
            let editor = workspace.active_editor(cx).unwrap().read(cx);
            let lines = editor.underlines().iter();
            lines
                .map(|it| (it.range.start, it.range.end))
                .collect::<Vec<_>>()
        })
    };
    let wait_for = |expected: &[(usize, usize)], cx: &mut gpui::VisualTestContext| {
        let start = std::time::Instant::now();
        while underlined(cx) != expected {
            let waited = start.elapsed() < std::time::Duration::from_secs(20);
            assert!(waited, "{:?} is not {expected:?}", underlined(cx));
            std::thread::sleep(std::time::Duration::from_millis(10));
            workspace.update(cx, |workspace, cx| {
                workspace.refresh_language_servers(cx);
                workspace.sync_documents(cx);
            });
            cx.run_until_parked();
        }
    };
    // The lines and characters the problems listed start at, all of them in the deck.
    let listed = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, _| {
            let problems = workspace.problems();
            assert!(problems.keys().all(|path| *path == real_deck));
            let starts = problems.values().flatten().map(|it| it.start());
            starts.map(|it| (it.line, it.character)).collect::<Vec<_>>()
        })
    };
    // The server says what it does when this is typed in the card.
    let type_in_card = |text: &str, cx: &mut gpui::VisualTestContext| {
        workspace.update(cx, |workspace, cx| {
            let mut files = workspace.open_files.iter();
            let view = files.find(|file| file.path == card).unwrap().views[0];
            let document = workspace.view_document(view, cx).unwrap();
            document.update(cx, |document, cx| document.replace(&[(0..0, text)], cx));
            workspace.sync_documents(cx);
        });
    };
    let reopen = |cx: &mut gpui::VisualTestContext| {
        workspace.update_in(cx, |workspace, window, cx| {
            let mut files = workspace.open_files.iter();
            let view = files.find(|file| file.path == deck).unwrap().views[0];
            workspace.close_view(view, window, cx);
            workspace.forget_closed_tabs(cx);
            workspace.sync_documents(cx);
        });
        let closed = listed(cx);
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_file(&deck, window, cx);
            workspace.sync_documents(cx);
        });
        cx.run_until_parked();
        closed
    };

    // Underlined, said on hover, and marked on the tab.
    wait_for(&[(8, 10)], cx);
    assert_eq!(listed(cx), [(1, 1)]);
    let editor = workspace.read_with(cx, |workspace, cx| workspace.active_editor(cx).unwrap());
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.step_problem(true, window, cx);
    });
    cx.run_until_parked();
    let said = editor.read_with(cx, |editor, _| editor.hover_text());
    assert_eq!(said.as_deref(), Some("fake: no such key"));
    let mark = workspace.read_with(cx, |workspace, cx| {
        let pane = workspace.area.pane.read(cx);
        pane.tab_problem(pane.tab_count() - 1)
    });
    assert_eq!(mark, Some(Severity::Error));

    // It follows the edits, at once.
    cx.simulate_keystrokes("cmd-up");
    cx.simulate_input("x\n");
    assert_eq!(underlined(cx), [(10, 12)]);
    assert_eq!(listed(cx), [(2, 1)]);
    // What is published now is about the text on disk: its first line is the second here.
    type_in_card("?", cx);
    wait_for(&[(3, 5)], cx);
    type_in_card("=", cx);
    wait_for(&[(10, 12)], cx);

    // Its text deleted, it is gone, also if the server says the same again; undone, it is
    // where the server said.
    workspace.update(cx, |workspace, cx| {
        let view = workspace.active_editor(cx).unwrap().entity_id();
        let document = workspace.view_document(view, cx).unwrap();
        document.update(cx, |document, cx| document.replace(&[(8..14, "")], cx));
        workspace.sync_documents(cx);
        assert!(workspace.diagnostics_of(&deck).is_empty());
        let place = |character: u32| serde_json::json!({"line": 1, "character": character});
        let range = serde_json::json!({"start": place(1), "end": place(3)});
        let error = serde_json::json!({
            "range": range, "severity": 1, "source": "fake", "message": "no such key",
        });
        let uri = xm_lsp::file_uri(&real_deck).unwrap();
        let params = serde_json::json!({"uri": uri, "diagnostics": [error]});
        let serial = workspace.language_servers[0].serial;
        workspace.diagnostics_published(serial, params, cx);
    });
    assert!(underlined(cx).is_empty());
    assert_eq!(listed(cx), []);
    cx.simulate_keystrokes("cmd-z cmd-z cmd-z");
    let modified = editor.read_with(cx, |editor, cx| editor.is_modified(cx));
    assert!(!modified);
    assert_eq!(underlined(cx), [(8, 10)]);

    // Closed without saving, it is where it is on disk; saved, where the edit took it.
    cx.simulate_keystrokes("cmd-up");
    cx.simulate_input("x\n");
    assert_eq!(underlined(cx), [(10, 12)]);
    assert_eq!(reopen(cx), [(1, 1)]);
    assert_eq!(underlined(cx), [(8, 10)]);
    cx.simulate_keystrokes("cmd-up");
    cx.simulate_input("x\n");
    cx.simulate_keystrokes("cmd-s");
    cx.run_until_parked();
    assert_eq!(reopen(cx), [(2, 1)]);
    assert_eq!(underlined(cx), [(10, 12)]);

    // The server finds nothing wrong any more.
    type_in_card("!", cx);
    wait_for(&[], cx);
    assert_eq!(listed(cx), []);
}

#[gpui::test]
fn the_problems_panel_lists_them_by_file_and_goes_to_them(cx: &mut TestAppContext) {
    let files = ["app/cards.toml", "app/a.card", "app/quiet.card"];
    let folder = TestFolder::new("problems-panel", &files);
    let (first, quiet) = (folder.0.join("app/a.card"), folder.0.join("app/quiet.card"));
    std::fs::write(&first, "héllo wörld\nsecond line\n").unwrap();
    std::fs::write(&quiet, "héllo\nwörld\n").unwrap();
    let (workspace, cx) = open_workspace(cx);
    let id = SharedString::from(ProblemsPanel::ID);
    cx.update(|_, cx| {
        let says = ["--diagnose".to_owned(), "--diagnose-beside".to_owned()];
        declare_card_server(&says, cx);
        let panels = cx.default_global::<BottomPanelRegistry>();
        let icon = xm_icons::Icon::TriangleAlert;
        panels
            .register(id.clone(), "Problems", icon, ProblemsPanel::build())
            .unwrap();
        panels.set_focus(&id, ProblemsPanel::focus());
    });
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap();
        workspace.open_file(&first, window, cx);
    });
    expect_project_roots(&workspace, &[("app", "cards/deck")], cx);

    // Nothing is wrong yet: no count in the tab.
    assert!(cx.debug_bounds("dock-tab-badge-problems").is_none());
    // What the workspace does every `WATCH_INTERVAL`, until there are so many problems.
    let wait = |counts: (usize, usize), cx: &mut gpui::VisualTestContext| {
        let start = std::time::Instant::now();
        while workspace.read_with(cx, |workspace, _| workspace.problem_counts()) != counts {
            let waited = start.elapsed() < std::time::Duration::from_secs(20);
            assert!(waited, "timed out waiting for {counts:?}");
            std::thread::sleep(std::time::Duration::from_millis(10));
            workspace.update(cx, |workspace, cx| {
                workspace.refresh_language_servers(cx);
                workspace.sync_documents(cx);
            });
            cx.run_until_parked();
        }
    };
    wait((3, 3), cx);
    assert!(cx.debug_bounds("dock-tab-badge-problems").is_some());

    // The counts of the status bar show the panel and give it the keyboard.
    workspace.update(cx, |workspace, cx| workspace.toggle_bottom_dock(cx));
    cx.run_until_parked();
    let click = |name: &'static str, cx: &mut gpui::VisualTestContext| {
        let place = cx.debug_bounds(name).expect(name).center();
        cx.simulate_click(place, gpui::Modifiers::default());
    };
    click("problems-status", cx);
    let shown = workspace.read_with(cx, |workspace, _| workspace.active_bottom_panel().cloned());
    assert_eq!(shown, Some(id.clone()));
    let rows = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, cx| {
            let (_, view) = workspace.bottom_panel_views.get(&id).unwrap();
            let panel = view.clone().downcast::<ProblemsPanel>().unwrap();
            panel.read(cx).row_texts(cx)
        })
    };
    let expected = [
        "a.card",
        "Error an error 1:2",
        "Warning a warning 2:1",
        "a.card.other",
        "Error an error 1:2",
        "Warning a warning 2:1",
        "quiet.card",
        "Error an error 2:1",
        // The place it has to do with. The one that is in no file has no row.
        "- because of this a.card 2:1",
        "Warning a warning 91:6",
    ];
    assert_eq!(rows(cx), expected);
    assert!(cx.debug_bounds("problem-row-0").is_some());

    // What is typed over the list keeps the problems that have it, whatever its case: in
    // the file, the message, the source or the code.
    let all = rows(cx);
    let shown_of = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, cx| {
            let (_, view) = workspace.bottom_panel_views.get(&id).unwrap();
            let panel = view.clone().downcast::<ProblemsPanel>().unwrap();
            panel.read(cx).shown_of(cx)
        })
    };
    let filter = |text: &str, cx: &mut gpui::VisualTestContext| {
        click("problems-filter", cx);
        cx.simulate_keystrokes("cmd-a backspace");
        cx.simulate_input(text);
        cx.run_until_parked();
    };
    assert_eq!(shown_of(cx), (6, 6));
    assert!(cx.debug_bounds("problems-shown").is_none());
    filter("QUIET", cx);
    assert_eq!(rows(cx), all[6..]);
    assert_eq!(shown_of(cx), (2, 6));
    assert!(cx.debug_bounds("problems-shown").is_some());
    filter("a warn", cx);
    let warnings = [&all[0], &all[2], &all[3], &all[5], &all[6], &all[9]];
    assert_eq!(rows(cx).iter().collect::<Vec<_>>(), warnings);
    filter("308", cx);
    assert_eq!(rows(cx), all[6..9]);
    filter("fake", cx);
    assert_eq!(rows(cx), all);
    filter("nothing has this", cx);
    assert_eq!((rows(cx).len(), shown_of(cx)), (0, (0, 6)));
    // The other counts are of them all.
    let counts = workspace.read_with(cx, |workspace, _| workspace.problem_counts());
    assert_eq!(counts, (3, 3));
    filter("", cx);
    assert_eq!(rows(cx), all);
    // A button hides those of a severity, and lists them again.
    click("problems-errors", cx);
    assert_eq!(rows(cx).iter().collect::<Vec<_>>(), warnings);
    click("problems-warnings", cx);
    assert_eq!(shown_of(cx), (0, 6));
    click("problems-errors", cx);
    click("problems-warnings", cx);
    assert_eq!(rows(cx), all);
    // From the list, a key goes to the field.
    click("problem-row-0", cx);
    click("problem-row-0", cx);
    cx.simulate_keystrokes("cmd-f");
    cx.simulate_input("quiet");
    assert_eq!(rows(cx).len(), 4);
    filter("", cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.show_bottom_panel(&id, window, cx);
    });
    cx.simulate_keystrokes("up up");

    // The keyboard walks them, and closes a file and opens it again.
    cx.simulate_keystrokes("down");
    assert_eq!(rows(cx)[1], "> Error an error 1:2");
    cx.simulate_keystrokes("left");
    assert_eq!(rows(cx)[0], "> a.card");
    cx.simulate_keystrokes("left");
    assert_eq!(rows(cx)[..2], ["> a.card", "a.card.other"]);
    cx.simulate_keystrokes("right down down");
    assert_eq!(rows(cx)[2], "> Warning a warning 2:1");

    // Enter goes to it: what is typed is typed there. The row is the same one, on its new
    // line, and stays so when the file gets problems of its own before it.
    let cursor = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, cx| {
            workspace.position_status(cx).unwrap().to_string()
        })
    };
    cx.simulate_keystrokes("enter");
    assert_eq!(cursor(cx), "2:1");
    cx.simulate_keystrokes("up enter");
    workspace.update(cx, |workspace, cx| workspace.sync_documents(cx));
    assert_eq!(rows(cx)[2], "> Warning a warning 3:1");

    // A click closes a file, or opens the one of a problem and leaves the keyboard in the list.
    click("problem-row-3", cx);
    assert_eq!(rows(cx)[3..5], ["> a.card.other", "quiet.card"]);
    click("problem-row-5", cx);
    assert_eq!(cursor(cx), "2:1");
    let active = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, cx| {
            let view = workspace.active_editor(cx).unwrap().entity_id();
            let mut files = workspace.open_files.iter();
            let file = files.find(|file| file.views.contains(&view)).unwrap();
            file.path.canonicalize().unwrap()
        })
    };
    assert_eq!(active(cx), quiet.canonicalize().unwrap());

    // So does one on a related place, in its own file, and Left goes from it to its problem
    // and from there to the file.
    cx.simulate_keystrokes("down");
    assert_eq!(rows(cx)[6], "> - because of this a.card 2:1");
    cx.run_until_parked();
    click("problem-row-6", cx);
    assert_eq!(active(cx), first.canonicalize().unwrap());
    assert_eq!(cursor(cx), "2:1");
    cx.simulate_keystrokes("left");
    assert_eq!(rows(cx)[5], "> Error an error 2:1");
    cx.simulate_keystrokes("left");
    assert_eq!(rows(cx)[4], "> quiet.card");

    // A file with warnings only is after those with errors, and the row stays selected.
    // Of thousands, only those on screen are drawn.
    workspace.update(cx, |workspace, cx| {
        let running = &mut workspace.language_servers[0];
        let mut one = Problem::error("of many".into(), "fake");
        one.severity = Severity::Warning;
        let many = vec![
            Diagnostic {
                range: Default::default(),
                problem: one
            };
            20_000
        ];
        running.problems.insert("/a/many.card".into(), many.into());
        cx.notify();
    });
    cx.run_until_parked();
    let texts = rows(cx);
    assert_eq!(texts.len(), 20_009);
    assert_eq!(texts[4], "> quiet.card");
    assert_eq!(texts[8], "many.card");
    assert!(cx.debug_bounds("problem-row-0").is_some());
    assert!(cx.debug_bounds("problem-row-10000").is_none());

    // The servers stop, and nothing is left of it.
    workspace.update(cx, |workspace, cx| workspace.stop_language_servers(cx));
    cx.run_until_parked();
    assert_eq!(rows(cx), Vec::<String>::new());
}

#[gpui::test]
fn the_next_and_the_previous_problem_are_gone_to_and_said(cx: &mut TestAppContext) {
    let files = ["app/cards.toml", "app/a.card", "app/quiet.card"];
    let folder = TestFolder::new("problem-steps", &files);
    let (first, quiet) = (folder.0.join("app/a.card"), folder.0.join("app/quiet.card"));
    std::fs::write(&first, "héllo wörld\nsecond line\n").unwrap();
    std::fs::write(&quiet, "héllo\nwörld\n").unwrap();
    let (workspace, cx) = open_workspace(cx);
    let says = ["--diagnose".to_owned(), "--diagnose-beside".to_owned()];
    cx.update(|_, cx| declare_card_server(&says, cx));
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap();
        workspace.open_file(&first, window, cx);
    });
    expect_project_roots(&workspace, &[("app", "cards/deck")], cx);
    let start = std::time::Instant::now();
    while workspace.read_with(cx, |workspace, _| workspace.problem_counts()) != (3, 3) {
        let waited = start.elapsed() < std::time::Duration::from_secs(20);
        assert!(waited, "timed out waiting for the problems");
        std::thread::sleep(std::time::Duration::from_millis(10));
        workspace.update(cx, |workspace, cx| {
            workspace.refresh_language_servers(cx);
            workspace.sync_documents(cx);
        });
        cx.run_until_parked();
    }
    // The file that is not there is none to stop in.
    workspace.update(cx, |workspace, cx| {
        let problems = &mut workspace.language_servers[0].problems;
        problems.retain(|path, _| !path.ends_with("a.card.other"));
        cx.notify();
    });
    cx.run_until_parked();

    // Where the cursor is, and the first line of what is said there.
    let press = |keys: &str, cx: &mut gpui::VisualTestContext| {
        cx.simulate_keystrokes(keys);
        workspace.read_with(cx, |workspace, cx| {
            let editor = workspace.active_editor(cx).unwrap();
            let editor = editor.read(cx);
            let view = workspace.area.pane.read(cx).active_view().unwrap();
            let view = view.entity_id();
            let mut files = workspace.open_files.iter();
            let file = files.find(|file| file.views.contains(&view)).unwrap();
            let name = file.path.file_name().unwrap().to_string_lossy();
            let said = editor.hover_text().unwrap_or_default();
            let said = said.lines().next().unwrap_or_default();
            let at = workspace.position_status(cx).unwrap();
            format!("{name} {at} {said}")
        })
    };
    // From the start of the first file through it, into the next one, whose second problem
    // is past its end, and around.
    let stops = [
        "a.card 1:2 fake: an error",
        "a.card 2:1 fake: a warning",
        "quiet.card 2:1 fake: an error",
        "quiet.card 3:1 fake: a warning",
    ];
    assert_eq!(press("cmd-up", cx), "a.card 1:1 ");
    for stop in stops.iter().chain(&stops) {
        assert_eq!(press("f8", cx), *stop);
    }
    // And back.
    for stop in stops.iter().rev().skip(1).chain(stops.iter().rev()) {
        assert_eq!(press("shift-f8", cx), *stop);
    }
    // From where the cursor is, not from the last stop.
    assert_eq!(press("cmd-down f8", cx), stops[2]);
    // Hints are not stopped at.
    workspace.update(cx, |workspace, _| {
        for open in &mut workspace.language_servers[0].documents {
            for found in &mut open.diagnostics {
                if found.problem.severity == Severity::Warning {
                    found.problem.severity = Severity::Hint;
                }
            }
        }
    });
    assert_eq!(press("f8", cx), stops[0]);
    assert_eq!(press("f8", cx), stops[2]);
}

#[gpui::test]
fn the_message_of_a_problem_is_after_its_line_as_the_setting_says(cx: &mut TestAppContext) {
    let files = ["app/cards.toml", "app/a.card", "settings.toml"];
    let folder = TestFolder::new("line-messages", &files);
    let (file, settings) = (folder.0.join("app/a.card"), folder.0.join("settings.toml"));
    std::fs::write(&file, "héllo wörld\nsecond line\n").unwrap();
    cx.update(|cx| {
        let mut registry = xm_settings::SettingsRegistry::default();
        register_problem_settings(&mut registry).unwrap();
        init_settings(registry, Some(settings.clone()), cx);
    });
    let (workspace, cx) = open_workspace(cx);
    cx.update(|_, cx| declare_card_server(&["--diagnose".to_owned()], cx));
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap();
        workspace.open_file(&file, window, cx);
    });
    expect_project_roots(&workspace, &[("app", "cards/deck")], cx);
    let editor = workspace.read_with(cx, |workspace, cx| workspace.active_editor(cx).unwrap());
    let wait = |done: &dyn Fn(&mut gpui::VisualTestContext) -> bool,
                cx: &mut gpui::VisualTestContext| {
        let start = std::time::Instant::now();
        while !done(cx) {
            let waited = start.elapsed() < std::time::Duration::from_secs(20);
            assert!(waited, "timed out waiting for the server");
            std::thread::sleep(std::time::Duration::from_millis(10));
            workspace.update(cx, |workspace, cx| {
                workspace.refresh_language_servers(cx);
                workspace.sync_documents(cx);
            });
            cx.run_until_parked();
        }
    };
    let counts = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, _| workspace.problem_counts())
    };
    wait(&|cx| counts(cx) == (2, 2), cx);
    // The texts after the lines, and whether they are only for the line of the cursor.
    let shown = |cx: &mut gpui::VisualTestContext| {
        editor.read_with(cx, |editor, cx| {
            let document = editor.document().read(cx);
            let texts = document.line_texts(&crate::line_messages::owner()).iter();
            let texts = texts.map(|it| (it.line, it.text.to_string(), it.color, it.at_cursor));
            texts.collect::<Vec<_>>()
        })
    };
    let set = |lines: &str, cx: &mut gpui::VisualTestContext| {
        std::fs::write(&settings, format!("problems.line_message = \"{lines}\"\n")).unwrap();
        cx.executor().advance_clock(xm_settings::READ_INTERVAL);
        cx.run_until_parked();
    };
    let both = |first: usize, at_cursor: bool| {
        let (error, warning) = (xm_theme::Color::Error, xm_theme::Color::Warning);
        vec![
            (first, "an error".to_owned(), Some(error), at_cursor),
            (first + 1, "a warning".to_owned(), Some(warning), at_cursor),
        ]
    };

    assert_eq!(shown(cx), []);
    set("cursor", cx);
    assert_eq!(shown(cx), both(0, true));
    set("every", cx);
    assert_eq!(shown(cx), both(0, false));

    // They go with their lines, and are not in the text: neither selected nor copied.
    cx.simulate_keystrokes("cmd-up");
    cx.simulate_input("ab");
    cx.simulate_keystrokes("enter");
    workspace.update(cx, |workspace, cx| workspace.sync_documents(cx));
    cx.run_until_parked();
    assert_eq!(shown(cx), both(1, false));
    cx.simulate_keystrokes("cmd-a cmd-c");
    let copied = cx.read_from_clipboard().and_then(|it| it.text());
    assert_eq!(copied.unwrap(), "ab\nhéllo wörld\nsecond line\n");

    // Off, there are none. On again, they go when the server finds nothing more.
    set("off", cx);
    assert_eq!(shown(cx), []);
    set("every", cx);
    assert_eq!(shown(cx), both(1, false));
    cx.simulate_keystrokes("cmd-up");
    cx.simulate_input("!");
    wait(&|cx| counts(cx) == (1, 2) || counts(cx) == (1, 1), cx);
    assert_eq!(shown(cx), []);
}

#[gpui::test]
fn files_with_problems_are_marked_in_the_explorer_and_on_their_tabs(cx: &mut TestAppContext) {
    let files = [
        "app/cards.toml",
        "app/src/a.card",
        "app/src/b.card",
        "app/src/quiet.card",
        "settings.toml",
    ];
    let folder = TestFolder::new("problem-marks", &files);
    let settings = folder.0.join("settings.toml");
    let first = folder.0.join("app/src/a.card");
    std::fs::write(&first, "one\ntwo\n").unwrap();
    std::fs::write(folder.0.join("app/src/b.card"), "one\ntwo\n").unwrap();
    cx.update(|cx| {
        let mut registry = xm_settings::SettingsRegistry::default();
        register_problem_settings(&mut registry).unwrap();
        init_settings(registry, Some(settings.clone()), cx);
    });
    let (workspace, cx) = open_workspace(cx);
    let says = ["--diagnose-beside".to_owned()];
    cx.update(|_, cx| declare_card_server(&says, cx));
    let explorer = explorer_of(&workspace, cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap();
        workspace.open_file(&first, window, cx);
    });
    expect_project_roots(&workspace, &[("app", "cards/deck")], cx);
    let start = std::time::Instant::now();
    while workspace.read_with(cx, |workspace, _| workspace.problem_counts()) != (1, 1) {
        let waited = start.elapsed() < std::time::Duration::from_secs(20);
        assert!(waited, "timed out waiting for the problems");
        std::thread::sleep(std::time::Duration::from_millis(10));
        workspace.update(cx, |workspace, cx| {
            workspace.refresh_language_servers(cx);
            workspace.sync_documents(cx);
        });
        cx.run_until_parked();
    }
    // Every mark, by its path from the folder.
    let real = folder.0.canonicalize().unwrap();
    let marks = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, cx| {
            let marks = workspace.problem_marks(cx);
            let text = |(path, mark): (&&std::path::Path, &crate::problem_marks::ProblemMark)| {
                let path = path.strip_prefix(&real).unwrap().display();
                format!("{path} {:?} {}", mark.worst, mark.count)
            };
            let mut marks: Vec<String> = marks.iter().map(text).collect();
            marks.sort();
            marks
        })
    };
    let tabs = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, cx| {
            let pane = workspace.area.pane.read(cx);
            let marked = (0..pane.tab_count()).map(|index| pane.tab_problem(index));
            marked.collect::<Vec<_>>()
        })
    };

    // The file, not open, and the folders above it, but not the open one.
    let quiet = "app/src/quiet.card Error 2";
    assert_eq!(marks(cx), ["app Error 2", "app/src Error 2", quiet]);
    let untitled = None;
    assert_eq!(tabs(cx), [untitled, None]);
    // A closed folder shows it, and the file its count.
    assert_eq!(explorer_rows(&explorer, cx), ["app/", "settings.toml"]);
    assert!(cx.debug_bounds("explorer-mark-0-Error-\u{2022}").is_some());
    cx.simulate_click(explorer_row(0), Modifiers::default());
    cx.simulate_click(explorer_row(1), Modifiers::default());
    let rows = explorer_rows(&explorer, cx);
    assert_eq!(rows[4].trim(), "quiet.card");
    assert!(cx.debug_bounds("explorer-mark-1-Error-\u{2022}").is_some());
    assert!(cx.debug_bounds("explorer-mark-4-Error-2").is_some());
    assert!(cx.debug_bounds("explorer-mark-2-Error-2").is_none());

    // Opened, its tab is marked, though it names the file another way.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_file(folder.0.join("app/src/quiet.card"), window, cx);
        workspace.sync_documents(cx);
    });
    cx.run_until_parked();
    assert_eq!(tabs(cx), [untitled, None, Some(Severity::Error)]);

    // Of a folder it is the worst of its files, which have each their own.
    workspace.update(cx, |workspace, cx| {
        let mut problem = Problem::error("a warning".into(), "fake");
        problem.severity = Severity::Warning;
        let range = Default::default();
        let mut hint = problem.clone();
        hint.severity = Severity::Hint;
        let problems = &mut workspace.language_servers[0].problems;
        let warning = Diagnostic { range, problem };
        problems.insert(real.join("app/src/b.card"), vec![warning].into());
        // A hint alone is nothing to mark.
        let hint = Diagnostic {
            range,
            problem: hint,
        };
        problems.insert(real.join("app/cards.toml"), vec![hint].into());
        cx.notify();
    });
    let both = [
        "app Error 3",
        "app/src Error 3",
        "app/src/b.card Warning 1",
        quiet,
    ];
    assert_eq!(marks(cx), both);

    // The setting turns them off, and on again.
    std::fs::write(&settings, "problems.mark_files = false\n").unwrap();
    cx.executor().advance_clock(xm_settings::READ_INTERVAL);
    cx.run_until_parked();
    assert_eq!(marks(cx), Vec::<String>::new());
    assert_eq!(tabs(cx), [untitled, None, None]);
    std::fs::write(&settings, "").unwrap();
    cx.executor().advance_clock(xm_settings::READ_INTERVAL);
    cx.run_until_parked();
    assert_eq!(tabs(cx), [untitled, None, Some(Severity::Error)]);

    // The problems go, and the marks with them.
    let serial = workspace.read_with(cx, |workspace, _| workspace.language_servers[0].serial);
    workspace.update(cx, |workspace, cx| {
        workspace.stop_language_server(serial, cx)
    });
    cx.run_until_parked();
    assert_eq!(marks(cx), Vec::<String>::new());
    assert_eq!(tabs(cx), [untitled, None, None]);
}

#[gpui::test]
fn hover_asks_the_language_server_and_shows_its_answer(cx: &mut TestAppContext) {
    let folder = TestFolder::new("lsp-hover", &["app/cards.toml", "app/a.card"]);
    let file = folder.0.join("app/a.card");
    std::fs::write(&file, "héllo wörld\nsecond line\nthird\n").unwrap();
    let (workspace, cx) = open_workspace(cx);
    cx.update(|_, cx| declare_card_server(&[], cx));
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap();
        workspace.open_file(&file, window, cx);
    });
    expect_project_roots(&workspace, &[("app", "cards/deck")], cx);
    let editor = workspace.read_with(cx, |workspace, cx| {
        let view = workspace.open_files[0].views[0];
        workspace.editor_of(view, cx).unwrap()
    });

    // Waits until `done` says so, doing meanwhile what the workspace does every
    // `WATCH_INTERVAL`.
    let wait = |what: &str,
                cx: &mut gpui::VisualTestContext,
                done: &dyn Fn(&mut gpui::VisualTestContext) -> bool| {
        let start = std::time::Instant::now();
        loop {
            workspace.update(cx, |workspace, cx| {
                workspace.refresh_language_servers(cx);
                workspace.sync_documents(cx);
            });
            cx.run_until_parked();
            if done(cx) {
                return;
            }
            let waited = start.elapsed() < std::time::Duration::from_secs(20);
            assert!(waited, "timed out waiting for {what}");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    };
    let shown =
        |cx: &mut gpui::VisualTestContext| editor.read_with(cx, |editor, _| editor.hover_text());
    wait("the server", cx, &|cx| {
        let servers = workspace.read_with(cx, |workspace, _| workspace.language_servers());
        servers
            .iter()
            .any(|server| server.state == LanguageServerState::Ready)
    });

    // Asked with the key inside `wörld`: the server is told where in its own units (é is
    // one), and its answer is shown.
    cx.simulate_keystrokes("cmd-up right right right right right right right");
    cx.simulate_keystrokes("cmd-k cmd-i");
    wait("the answer", cx, &|cx| shown(cx).is_some());
    let first = "hover at 0:7\n```card\ncode\n```";
    assert_eq!(shown(cx).as_deref(), Some(first));
    cx.simulate_keystrokes("escape");
    assert_eq!(shown(cx), None);

    // An answer that comes after its question was taken back is not shown: this server is
    // slow on the second line. When the answer to the next question is there, that one has
    // come too.
    cx.simulate_keystrokes("down");
    cx.simulate_keystrokes("cmd-k cmd-i");
    cx.simulate_keystrokes("escape");
    cx.simulate_keystrokes("up");
    cx.simulate_keystrokes("cmd-k cmd-i");
    wait("the answer", cx, &|cx| shown(cx).is_some());
    assert_eq!(shown(cx).as_deref(), Some(first));

    // Nothing to say about a place: nothing is shown. The question after it is answered.
    cx.simulate_keystrokes("down down");
    cx.simulate_keystrokes("cmd-k cmd-i");
    cx.simulate_keystrokes("up up left");
    cx.simulate_keystrokes("cmd-k cmd-i");
    wait("the answer", cx, &|cx| shown(cx).is_some());
    assert_eq!(
        shown(cx).as_deref(),
        Some("hover at 0:6\n```card\ncode\n```")
    );
}

#[gpui::test]
fn completions_come_from_the_language_server_and_are_written(cx: &mut TestAppContext) {
    let folder = TestFolder::new("lsp-completion", &["app/cards.toml", "app/a.card"]);
    let file = folder.0.join("app/a.card");
    std::fs::write(&file, "wörld \nslow \n").unwrap();
    let (workspace, cx) = open_workspace(cx);
    cx.update(|_, cx| declare_card_server(&[], cx));
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap();
        workspace.open_file(&file, window, cx);
    });
    expect_project_roots(&workspace, &[("app", "cards/deck")], cx);
    let editor = workspace.read_with(cx, |workspace, cx| {
        let view = workspace.open_files[0].views[0];
        workspace.editor_of(view, cx).unwrap()
    });

    // Waits until `done` says so, doing meanwhile what the workspace does every
    // `WATCH_INTERVAL`.
    let wait = |what: &str,
                cx: &mut gpui::VisualTestContext,
                done: &dyn Fn(&mut gpui::VisualTestContext) -> bool| {
        let start = std::time::Instant::now();
        loop {
            workspace.update(cx, |workspace, cx| {
                workspace.refresh_language_servers(cx);
                workspace.sync_documents(cx);
            });
            cx.run_until_parked();
            if done(cx) {
                return;
            }
            let waited = start.elapsed() < std::time::Duration::from_secs(20);
            assert!(waited, "timed out waiting for {what}");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    };
    // The labels the list shows, each with its detail if it has one.
    let shown = |cx: &mut gpui::VisualTestContext| -> Vec<String> {
        editor.read_with(cx, |editor, _| {
            let items = editor.shown_completions().0;
            let line = |item: &&xm_editor::Completion| match &item.detail {
                Some(detail) => format!("{} ({detail})", item.label),
                None => item.label.clone(),
            };
            items.iter().map(line).collect()
        })
    };
    let text = |cx: &mut gpui::VisualTestContext| editor.read_with(cx, |it, _| it.buffer().text());
    wait("the server", cx, &|cx| {
        let servers = workspace.read_with(cx, |workspace, _| workspace.language_servers());
        servers
            .iter()
            .any(|server| server.state == LanguageServerState::Ready)
    });

    // An answer that comes after its question was taken back is not shown: this server is
    // slow on the second line. When the answer to the next question is there, that one has
    // come too. The server is told where in its own units (ö is one).
    cx.simulate_keystrokes("cmd-up down cmd-right");
    cx.simulate_input("z");
    cx.simulate_keystrokes("escape backspace up cmd-right");
    cx.simulate_input("z");
    wait("the items", cx, &|cx| !shown(cx).is_empty());
    assert_eq!(shown(cx), ["zero()", "zebra (at 0:7)"]);

    // Typing on filters what came, and the chosen one is written over the word.
    cx.simulate_input("e");
    cx.simulate_input("b");
    assert_eq!(shown(cx), ["zebra (at 0:7)"]);
    cx.simulate_keystrokes("enter");
    assert_eq!(text(cx), "wörld zebra\nslow \n");

    // A character the server wants to be asked after asks too, and it is told so: its
    // item for that replaces the character, and comes with an edit somewhere else.
    cx.simulate_input(".");
    wait("the items", cx, &|cx| !shown(cx).is_empty());
    assert_eq!(shown(cx), ["dot", "zero()", "zebra (at 0:12)"]);
    cx.simulate_input("d");
    assert_eq!(shown(cx), ["dot"]);
    cx.simulate_keystrokes("tab");
    assert_eq!(text(cx), "# dot\nwörld zebra->dot\nslow \n");
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(text(cx), "wörld zebra.d\nslow \n");

    workspace.update(cx, |workspace, cx| workspace.stop_language_servers(cx));
}

#[gpui::test]
fn go_to_definition_asks_the_language_server_and_goes_there(cx: &mut TestAppContext) {
    let files = ["app/cards.toml", "app/a.card", "app/b.card"];
    let folder = TestFolder::new("lsp-definition", &files);
    let file = folder.0.join("app/a.card");
    std::fs::write(&file, "one\ntwo\nthree\n").unwrap();
    std::fs::write(folder.0.join("app/b.card"), "one\nh\u{e9}llo\n").unwrap();
    let (workspace, cx) = open_workspace(cx);
    cx.update(|_, cx| declare_card_server(&[], cx));
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap();
        workspace.open_file(&file, window, cx);
    });
    expect_project_roots(&workspace, &[("app", "cards/deck")], cx);

    // Waits until `done` says so, doing meanwhile what the workspace does every
    // `WATCH_INTERVAL`.
    let wait = |what: &str,
                cx: &mut gpui::VisualTestContext,
                done: &dyn Fn(&mut gpui::VisualTestContext) -> bool| {
        let start = std::time::Instant::now();
        loop {
            workspace.update(cx, |workspace, cx| {
                workspace.refresh_language_servers(cx);
                workspace.sync_documents(cx);
            });
            cx.run_until_parked();
            if done(cx) {
                return;
            }
            let waited = start.elapsed() < std::time::Duration::from_secs(20);
            assert!(waited, "timed out waiting for {what}");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    };
    // The file of the active tab and where the cursor is in it.
    let cursor = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, cx| {
            let view = workspace.area.pane.read(cx).active_view().cloned().unwrap();
            let id = view.entity_id();
            let editor = view.downcast::<Editor>().unwrap().read(cx);
            let of_view = |file: &&file_tab::OpenFile| file.views.contains(&id);
            let path = &workspace.open_files.iter().find(of_view).unwrap().path;
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            (name, editor.selection().head())
        })
    };
    wait("the server", cx, &|cx| {
        let servers = workspace.read_with(cx, |workspace, _| workspace.language_servers());
        servers
            .iter()
            .any(|server| server.state == LanguageServerState::Ready)
    });

    // One definition, in a file that is not open: it opens with the cursor where the
    // server said, in the server's units (`é` is one), and the keyboard.
    cx.simulate_keystrokes("cmd-up f12");
    wait("the other file", cx, &|cx| cursor(cx).0 == "b.card");
    assert_eq!(cursor(cx), ("b.card".to_string(), 8));
    cx.simulate_input("!");
    assert_eq!(cursor(cx), ("b.card".to_string(), 9));

    // Several: the user picks from a list, here the one in the file asked from.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_file(&file, window, cx)
    });
    cx.simulate_keystrokes("cmd-up down f12");
    let picker = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, cx| {
            let (picker, _) = workspace.command_palette.as_ref()?;
            let rows = picker.read(cx).rows();
            Some(rows.map(ToString::to_string).collect::<Vec<_>>())
        })
    };
    wait("the list", cx, &|cx| picker(cx).is_some());
    let separator = std::path::MAIN_SEPARATOR;
    let offered = [
        format!("app{separator}a.card:3:2"),
        format!("app{separator}b.card:1:1"),
    ];
    assert_eq!(picker(cx).unwrap(), offered);
    cx.simulate_keystrokes("enter");
    assert_eq!(picker(cx), None);
    assert_eq!(cursor(cx), ("a.card".to_string(), 9));

    // None: the user is told.
    let center = cx.update(|_, cx| NotificationCenter::global(cx));
    let told = |cx: &mut gpui::VisualTestContext| -> Vec<String> {
        center.read_with(cx, |center, _| {
            let texts = center.shown().map(|(_, shown)| shown.text.to_string());
            texts.collect()
        })
    };
    assert_eq!(told(cx), [""; 0]);
    cx.simulate_keystrokes("f12");
    wait("the message", cx, &|cx| !told(cx).is_empty());
    assert_eq!(told(cx), ["No definition found"]);
    assert_eq!(cursor(cx), ("a.card".to_string(), 9));
}

#[gpui::test]
fn format_document_makes_the_changes_the_language_server_says(cx: &mut TestAppContext) {
    let folder = TestFolder::new("lsp-formatting", &["app/cards.toml", "app/a.card"]);
    let file = folder.0.join("app/a.card");
    std::fs::write(&file, "one\n  two\nthree\n").unwrap();
    let (workspace, cx) = open_workspace(cx);
    cx.update(|_, cx| declare_card_server(&[], cx));
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap();
        workspace.open_file(&file, window, cx);
    });
    expect_project_roots(&workspace, &[("app", "cards/deck")], cx);
    let editor = workspace.read_with(cx, |workspace, cx| {
        let view = workspace.open_files[0].views[0];
        workspace.editor_of(view, cx).unwrap()
    });

    // Waits until `done` says so, doing meanwhile what the workspace does every
    // `WATCH_INTERVAL`.
    let wait = |what: &str,
                cx: &mut gpui::VisualTestContext,
                done: &dyn Fn(&mut gpui::VisualTestContext) -> bool| {
        let start = std::time::Instant::now();
        loop {
            workspace.update(cx, |workspace, cx| {
                workspace.refresh_language_servers(cx);
                workspace.sync_documents(cx);
            });
            cx.run_until_parked();
            if done(cx) {
                return;
            }
            let waited = start.elapsed() < std::time::Duration::from_secs(20);
            assert!(waited, "timed out waiting for {what}");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    };
    // The text, and where the cursor is in it.
    let state = |cx: &mut gpui::VisualTestContext| {
        editor.read_with(cx, |editor, _| {
            (editor.buffer().text(), editor.selection().head())
        })
    };
    wait("the server", cx, &|cx| {
        let servers = workspace.read_with(cx, |workspace, _| workspace.language_servers());
        servers
            .iter()
            .any(|server| server.state == LanguageServerState::Ready)
    });

    // The server is asked for the two spaces the text is indented with, and says so.
    // The changes are made, and the cursor, inside `three`, is still where it was in it.
    cx.simulate_keystrokes("cmd-up down down right right");
    assert_eq!(state(cx).1, 12);
    cx.simulate_keystrokes("shift-alt-f");
    wait("the changes", cx, &|cx| state(cx).0.starts_with("//2 "));
    assert_eq!(state(cx), ("//2 one\ntwo\nthree\n".to_string(), 14));
    // They are one step to undo.
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(state(cx).0, "one\n  two\nthree\n");

    // An answer about a text that changed since is dropped: when the answer to the next
    // question is there, that one has come too, and was not made.
    cx.simulate_keystrokes("cmd-down shift-alt-f");
    cx.simulate_input("x");
    cx.simulate_keystrokes("shift-alt-f");
    wait("the changes", cx, &|cx| state(cx).0.starts_with("//2 "));
    assert_eq!(state(cx), ("//2 one\ntwo\nthree\nx".to_string(), 19));
}

#[gpui::test]
fn a_workspace_edit_changes_open_and_closed_files_or_none(cx: &mut TestAppContext) {
    use serde_json::json;

    let files = ["app/cards.toml", "app/a.card", "app/b.card"];
    let folder = TestFolder::new("workspace-edit", &files);
    let (open, closed) = (folder.0.join("app/a.card"), folder.0.join("app/b.card"));
    std::fs::write(&open, "one\ntwo\n").unwrap();
    std::fs::write(&closed, "\u{feff}alpha\r\nbeta\r\n").unwrap();
    let (workspace, cx) = open_workspace(cx);
    cx.update(|_, cx| declare_card_server(&[], cx));
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap();
        workspace.open_file(&open, window, cx);
    });
    expect_project_roots(&workspace, &[("app", "cards/deck")], cx);
    let editor = workspace.read_with(cx, |workspace, cx| {
        let view = workspace.open_files[0].views[0];
        workspace.editor_of(view, cx).unwrap()
    });
    // The server, and the open document as it knows it: its name and its version.
    let told = |cx: &mut gpui::VisualTestContext| {
        workspace.update(cx, |workspace, cx| {
            workspace.refresh_language_servers(cx);
            workspace.sync_documents(cx);
            let running = workspace.language_servers.first()?;
            let synced = &running.documents.first()?.synced;
            Some((running.serial, synced.uri().to_string(), synced.version()))
        })
    };
    let start = std::time::Instant::now();
    while told(cx).is_none() {
        cx.run_until_parked();
        let waited = start.elapsed() < std::time::Duration::from_secs(20);
        assert!(waited, "timed out waiting for the server");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let (server, uri, version) = told(cx).unwrap();
    let other = uri.replace("a.card", "b.card");
    let range = |line: u32, from: u32, to: u32| {
        let at = |character: u32| json!({"line": line, "character": character});
        json!({"start": at(from), "end": at(to)})
    };
    // Two changes to the open file, computed for `version` of it, and `in_closed` to the
    // other.
    let edit = |version: i32, in_closed: serde_json::Value| {
        let in_open = json!([
            {"range": range(0, 0, 3), "newText": "ONE"},
            {"range": range(1, 3, 3), "newText": "!"},
        ]);
        let changes = json!([
            {"textDocument": {"uri": uri, "version": version}, "edits": in_open},
            {"textDocument": {"uri": other, "version": null}, "edits": in_closed},
        ]);
        xm_lsp::workspace_edit(json!({"documentChanges": changes})).unwrap()
    };
    let apply = |edit: xm_lsp::WorkspaceEdit, cx: &mut gpui::VisualTestContext| {
        workspace.update_in(cx, |workspace, window, cx| {
            applied(workspace.apply_workspace_edit(server, &edit, window, cx))
        })
    };
    // The text in the editor, the text on disk of the other file, and the open files.
    let state = |cx: &mut gpui::VisualTestContext| {
        let text = editor.read_with(cx, |editor, _| editor.buffer().text());
        let tabs = workspace.read_with(cx, |workspace, _| workspace.open_files.len());
        (text, std::fs::read_to_string(&closed).unwrap(), tabs)
    };
    let fits = json!([{"range": range(1, 0, 4), "newText": "BETA"}]);

    // The open file changes in its editor and the other on disk, with its line endings and byte
    // order mark, without a tab.
    assert_eq!(apply(edit(version, fits.clone()), cx), Ok(()));
    let changed = (
        "ONE\ntwo!\n".to_string(),
        "\u{feff}alpha\r\nBETA\r\n".to_string(),
        1,
    );
    assert_eq!(state(cx), changed);
    // What was not saved is the open file. One undo takes the changes back in both, and
    // one redo makes them again.
    assert_eq!(std::fs::read_to_string(&open).unwrap(), "one\ntwo\n");
    cx.simulate_keystrokes("cmd-z");
    let undone = (
        "one\ntwo\n".to_string(),
        "\u{feff}alpha\r\nbeta\r\n".to_string(),
        1,
    );
    assert_eq!(state(cx), undone);
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(state(cx), undone);
    cx.simulate_keystrokes("cmd-shift-z");
    assert_eq!(state(cx), changed);
    cx.simulate_keystrokes("cmd-shift-z cmd-z");
    assert_eq!(state(cx), undone);

    // Changes computed for a text that is no longer the document's: nothing is made, in
    // either file, and the user is told.
    let stale = told(cx).unwrap().2;
    cx.simulate_keystrokes("cmd-down");
    cx.simulate_input("x");
    let other_change = json!([{"range": range(0, 0, 5), "newText": "A"}]);
    let refused = apply(edit(stale, other_change), cx);
    assert!(refused.unwrap_err().contains("a.card changed since"));
    let typed = ("one\ntwo\nx".to_string(), undone.1.clone(), 1);
    assert_eq!(state(cx), typed);
    let center = cx.update(|_, cx| NotificationCenter::global(cx));
    let shown = center.read_with(cx, |center, _| {
        let shown = center.shown().map(|(_, shown)| shown.clone());
        shown.collect::<Vec<_>>()
    });
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].source, "Cards");
    assert!(shown[0].text.starts_with("The changes were not made: "));

    // Changes that do not fit the other file, here two of the same text: none is made in
    // the open one either.
    let current = told(cx).unwrap().2;
    assert_ne!(current, stale);
    let overlapping = json!([
        {"range": range(0, 0, 5), "newText": "A"},
        {"range": range(0, 2, 4), "newText": "B"},
    ]);
    let refused = apply(edit(current, overlapping), cx);
    assert!(refused.unwrap_err().contains("do not fit the text of"));
    assert_eq!(state(cx), typed);
    // A file that cannot be read, and a server that is not there.
    std::fs::remove_file(&closed).unwrap();
    assert!(apply(edit(current, fits.clone()), cx).is_err());
    let gone = workspace.update_in(cx, |workspace, window, cx| {
        applied(workspace.apply_workspace_edit(server + 1, &edit(current, fits), window, cx))
    });
    assert!(gone.unwrap_err().contains("is gone"));
    let text = editor.read_with(cx, |editor, _| editor.buffer().text());
    assert_eq!(text, typed.0);
}

#[gpui::test]
fn workspace_edits_are_undone_and_redone_as_one(cx: &mut TestAppContext) {
    use serde_json::json;

    let files = ["app/cards.toml", "app/a.card", "app/b.card", "app/c.card"];
    let folder = TestFolder::new("workspace-edit-undo", &files);
    let path = |name: &str| folder.0.join("app").join(name);
    std::fs::write(path("a.card"), "one\n").unwrap();
    std::fs::write(path("b.card"), "two\n").unwrap();
    std::fs::write(path("c.card"), "three\n").unwrap();
    let (workspace, cx) = open_workspace(cx);
    cx.update(|_, cx| declare_card_server(&[], cx));
    // Two files are open, the first in the active tab; the third is not.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap();
        workspace.open_file(path("b.card"), window, cx);
        workspace.open_file(path("a.card"), window, cx);
    });
    expect_project_roots(&workspace, &[("app", "cards/deck")], cx);
    let told = |cx: &mut gpui::VisualTestContext| {
        workspace.update(cx, |workspace, cx| {
            workspace.refresh_language_servers(cx);
            workspace.sync_documents(cx);
            let running = workspace.language_servers.first()?;
            let synced = &running.documents.first()?.synced;
            Some((running.serial, synced.uri().to_string()))
        })
    };
    let start = std::time::Instant::now();
    while told(cx).is_none() {
        cx.run_until_parked();
        let waited = start.elapsed() < std::time::Duration::from_secs(20);
        assert!(waited, "timed out waiting for the server");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let (server, uri) = told(cx).unwrap();
    let folder_uri = uri.rsplit_once('/').unwrap().0.to_string();
    // Writes `word` at the start of each of the files.
    let prefix = |word: &str, files: &[&str], cx: &mut gpui::VisualTestContext| {
        let at = json!({"line": 0, "character": 0});
        let edits = json!([{"range": {"start": at, "end": at}, "newText": word}]);
        let changes: serde_json::Map<String, serde_json::Value> = files
            .iter()
            .map(|file| (format!("{folder_uri}/{file}"), edits.clone()))
            .collect();
        let edit = xm_lsp::workspace_edit(json!({"changes": changes})).unwrap();
        let done = workspace.update_in(cx, |workspace, window, cx| {
            applied(workspace.apply_workspace_edit(server, &edit, window, cx))
        });
        assert_eq!(done, Ok(()));
    };
    // The texts of the two open files, and of the third on disk.
    let state = |cx: &mut gpui::VisualTestContext| {
        let text = |file: &str, cx: &mut gpui::VisualTestContext| {
            workspace.read_with(cx, |workspace, cx| {
                let document = workspace.document_of(&path(file), cx).unwrap();
                document.read(cx).buffer().text().replace('\n', "")
            })
        };
        let closed = std::fs::read_to_string(path("c.card")).unwrap();
        [
            text("a.card", cx),
            text("b.card", cx),
            closed.replace('\n', ""),
        ]
    };
    let center = cx.update(|_, cx| NotificationCenter::global(cx));
    let said = |cx: &mut gpui::VisualTestContext| -> Vec<String> {
        center.read_with(cx, |center, _| {
            let texts = center.shown().map(|(_, shown)| shown.text.to_string());
            texts.collect()
        })
    };

    // Two edits, one on the other. Undo in the active editor takes each back in all its
    // files, the last first, and redo makes them again.
    prefix("1-", &["a.card", "b.card", "c.card"], cx);
    prefix("2-", &["a.card", "c.card"], cx);
    assert_eq!(state(cx), ["2-1-one", "1-two", "2-1-three"]);
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(state(cx), ["1-one", "1-two", "1-three"]);
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(state(cx), ["one", "two", "three"]);
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(state(cx), ["one", "two", "three"]);
    cx.simulate_keystrokes("cmd-shift-z");
    assert_eq!(state(cx), ["1-one", "1-two", "1-three"]);
    cx.simulate_keystrokes("cmd-shift-z");
    assert_eq!(state(cx), ["2-1-one", "1-two", "2-1-three"]);

    // What is typed after an edit is undone by itself, and then the edit as one.
    cx.simulate_keystrokes("cmd-down");
    cx.simulate_input("x");
    assert_eq!(state(cx), ["2-1-onex", "1-two", "2-1-three"]);
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(state(cx), ["2-1-one", "1-two", "2-1-three"]);
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(state(cx), ["1-one", "1-two", "1-three"]);
    assert_eq!(said(cx), [""; 0]);

    // A file of the edit that changed since stops its undo: nothing is taken back, the
    // user is told, and the next undo is the document's own.
    std::fs::write(path("c.card"), "1-three, changed\n").unwrap();
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(state(cx), ["1-one", "1-two", "1-three, changed"]);
    let said = said(cx);
    assert_eq!(said.len(), 1);
    assert!(said[0].starts_with("Nothing was undone: "), "{said:?}");
    assert!(said[0].contains("c.card changed since"), "{said:?}");
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(state(cx), ["one", "1-two", "1-three, changed"]);
}

#[gpui::test]
fn a_workspace_edit_creates_and_renames_files_among_its_changes(cx: &mut TestAppContext) {
    use serde_json::{Value, json};

    let files = ["app/cards.toml", "app/a.card", "app/b.card"];
    let folder = TestFolder::new("workspace-edit-files", &files);
    let path = |name: &str| folder.0.join("app").join(name);
    std::fs::write(path("a.card"), "one\n").unwrap();
    std::fs::write(path("b.card"), "two\n").unwrap();
    let (workspace, cx) = open_workspace(cx);
    cx.update(|_, cx| declare_card_server(&[], cx));
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap();
        workspace.open_file(path("a.card"), window, cx);
    });
    expect_project_roots(&workspace, &[("app", "cards/deck")], cx);
    let told = |cx: &mut gpui::VisualTestContext| {
        workspace.update(cx, |workspace, cx| {
            workspace.refresh_language_servers(cx);
            workspace.sync_documents(cx);
            let running = workspace.language_servers.first()?;
            let synced = &running.documents.first()?.synced;
            Some((running.serial, synced.uri().to_string()))
        })
    };
    let start = std::time::Instant::now();
    while told(cx).is_none() {
        cx.run_until_parked();
        let waited = start.elapsed() < std::time::Duration::from_secs(20);
        assert!(waited, "timed out waiting for the server");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let (server, uri) = told(cx).unwrap();
    let folder_uri = uri.rsplit_once('/').unwrap().0.to_string();
    let uri = |name: &str| format!("{folder_uri}/{name}");
    // The operations a server writes.
    let write = |name: &str, text: &str| {
        let at = json!({"line": 0, "character": 0});
        let edits = json!([{"range": {"start": at, "end": at}, "newText": text}]);
        json!({"textDocument": {"uri": uri(name), "version": null}, "edits": edits})
    };
    let create = |name: &str, options: Value| json!({"kind": "create", "uri": uri(name), "options": options});
    let rename =
        |from: &str, to: &str| json!({"kind": "rename", "oldUri": uri(from), "newUri": uri(to)});
    let apply = |changes: Value, cx: &mut gpui::VisualTestContext| {
        let edit = xm_lsp::workspace_edit(json!({"documentChanges": changes})).unwrap();
        workspace.update_in(cx, |workspace, window, cx| {
            applied(workspace.apply_workspace_edit(server, &edit, window, cx))
        })
    };
    // What each file has on disk, where the open file is and what its editor shows.
    let state = |cx: &mut gpui::VisualTestContext| {
        let names = ["a.card", "moved/a2.card", "b.card", "b2.card", "new/n.card"];
        let mut on_disk: Vec<(&str, String)> = Vec::new();
        for name in names {
            on_disk.extend(
                std::fs::read_to_string(path(name))
                    .ok()
                    .map(|text| (name, text)),
            );
        }
        let open = workspace.read_with(cx, |workspace, cx| {
            let file = &workspace.open_files[0];
            let document = workspace.document_of(&file.path, cx).unwrap();
            // From the project, however the folder it is in is spelled.
            let whole = file.path.to_string_lossy();
            let inside = whole.rsplit_once("/app/").unwrap().1.to_string();
            (inside, document.read(cx).buffer().text())
        });
        (on_disk, open)
    };
    let text = |name: &'static str, text: &str| (name, text.to_string());
    let before = (
        vec![text("a.card", "one\n"), text("b.card", "two\n")],
        ("a.card".to_string(), "one\n".to_string()),
    );
    assert_eq!(state(cx), before);

    // A file is created and written, one is renamed and then changed under its new name
    // (it is open: its tab follows, with the change unsaved), one is changed and then
    // renamed. Creating what is there, if that is to be ignored, does nothing.
    let changes = json!([
        create("new/n.card", json!({})),
        write("new/n.card", "hello\n"),
        rename("a.card", "moved/a2.card"),
        write("moved/a2.card", "A-"),
        write("b.card", "B-"),
        rename("b.card", "b2.card"),
        create("b2.card", json!({"ignoreIfExists": true})),
    ]);
    assert_eq!(apply(changes, cx), Ok(()));
    let after = (
        vec![
            text("moved/a2.card", "one\n"),
            text("b2.card", "B-two\n"),
            text("new/n.card", "hello\n"),
        ],
        ("moved/a2.card".to_string(), "A-one\n".to_string()),
    );
    assert_eq!(state(cx), after);

    // One undo takes all of it back, and one redo makes it again.
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(state(cx), before);
    cx.simulate_keystrokes("cmd-shift-z");
    assert_eq!(state(cx), after);
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(state(cx), before);
    // Not while there is something where a file is to be again.
    std::fs::write(path("b2.card"), "").unwrap();
    cx.simulate_keystrokes("cmd-shift-z");
    std::fs::remove_file(path("b2.card")).unwrap();
    assert_eq!(state(cx), before);

    // What cannot be done refuses the whole edit: nothing of it is made.
    let delete = |name: &str, recursive: bool| json!({"kind": "delete", "uri": uri(name), "options": {"recursive": recursive}});
    let project = folder_uri.rsplit_once('/').unwrap().0;
    std::fs::create_dir_all(path("old/deep")).unwrap();
    std::fs::write(path("old/deep/x.bin"), [0, 159, 146]).unwrap();
    let refused = [
        (create("b.card", json!({})), "b.card is there already"),
        (rename("a.card", "b.card"), "b.card is there already"),
        (rename("c.card", "d.card"), "c.card is not there"),
        (delete("c.card", false), "c.card is not there"),
        (delete("old", false), "old has files in it"),
        (
            json!({"kind": "delete", "uri": project, "options": {"recursive": true}}),
            "has the project in it",
        ),
    ];
    for (operation, why) in refused {
        let changes = json!([
            create("new/n.card", json!({})),
            write("a.card", "x"),
            operation
        ]);
        let said = apply(changes, cx).unwrap_err();
        assert!(said.contains(why), "{said}");
        assert_eq!(state(cx), before);
    }
    // Nor is a file changed by the name it no longer has.
    let changes = json!([rename("b.card", "b2.card"), write("b.card", "x")]);
    assert!(
        apply(changes, cx)
            .unwrap_err()
            .contains("b.card is not there")
    );
    assert_eq!(state(cx), before);

    // Files are deleted and written over, whatever is in them; the tab of one that another
    // is created over shows that one.
    let tabs = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, cx| {
            let pane = workspace.area.pane.read(cx);
            let tab = |at| (pane.title(at).unwrap().to_string(), pane.is_tab_deleted(at));
            (0..pane.tab_count()).map(tab).collect::<Vec<_>>()
        })
    };
    let tab = |title: &str, deleted| (title.to_string(), deleted);
    let shown = |name: &str, cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, cx| {
            let document = workspace.document_of(&path(name), cx)?;
            Some(document.read(cx).buffer().text())
        })
    };
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_file(path("b.card"), window, cx);
        workspace.open_file(path("a.card"), window, cx);
    });
    let open = [
        tab("Untitled-1", false),
        tab("a.card", false),
        tab("b.card", false),
    ];
    assert_eq!(tabs(cx), open);
    let changes = json!([
        write("a.card", "A-"),
        write("b.card", "lost"),
        create("b.card", json!({"overwrite": true})),
        write("b.card", "new\n"),
        delete("old", true),
        json!({"kind": "delete", "uri": uri("c.card"), "options": {"ignoreIfNotExists": true}}),
    ]);
    assert_eq!(apply(changes, cx), Ok(()));
    let over = (
        vec![text("a.card", "one\n"), text("b.card", "new\n")],
        ("a.card".to_string(), "A-one\n".to_string()),
    );
    for _ in 0..2 {
        assert_eq!(state(cx), over);
        assert_eq!(shown("b.card", cx).as_deref(), Some("new\n"));
        assert_eq!(tabs(cx), open);
        assert!(!path("old").exists());
        cx.simulate_keystrokes("cmd-z");
        assert_eq!(state(cx), before);
        assert_eq!(shown("b.card", cx).as_deref(), Some("two\n"));
        let kept = std::fs::read(path("old/deep/x.bin")).unwrap();
        assert_eq!(kept, [0, 159, 146]);
        cx.simulate_keystrokes("cmd-shift-z");
    }
    cx.simulate_keystrokes("cmd-z");

    // A file goes over another, whose tab closes, and takes its name.
    let over = json!({"kind": "rename", "oldUri": uri("a.card"), "newUri": uri("b.card"), "options": {"overwrite": true}});
    assert_eq!(apply(json!([over, write("b.card", "A-")]), cx), Ok(()));
    let moved = (
        vec![text("b.card", "one\n")],
        ("b.card".to_string(), "A-one\n".to_string()),
    );
    assert_eq!(state(cx), moved);
    assert_eq!(tabs(cx), [tab("Untitled-1", false), tab("b.card", false)]);
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(state(cx), before);

    // One with unsaved changes is not written over. If it is deleted its tab stays, marked
    // until the file is back.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_file(path("b.card"), window, cx);
    });
    cx.simulate_input("x");
    let said = apply(json!([over]), cx).unwrap_err();
    assert!(said.contains("b.card has unsaved changes"), "{said}");
    assert_eq!(state(cx), before);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_file(path("a.card"), window, cx);
    });
    let changes = json!([write("a.card", "A-"), delete("b.card", false)]);
    assert_eq!(apply(changes, cx), Ok(()));
    assert!(!path("b.card").exists());
    assert!(tabs(cx).contains(&tab("b.card", true)), "{:?}", tabs(cx));
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(state(cx), before);
    assert!(tabs(cx).contains(&tab("b.card", false)), "{:?}", tabs(cx));
    assert!(shown("b.card", cx).unwrap().contains('x'));

    // What was deleted is held until the window closes, and then goes to the Trash (which
    // in these tests is nowhere).
    std::fs::write(path("held-until-closed.card"), "").unwrap();
    let held = || {
        let folder = std::env::temp_dir().join(format!("xmide-kept-{}", std::process::id()));
        let places = std::fs::read_dir(folder).into_iter().flatten().flatten();
        let mut names = places.map(|place| place.path().join("held-until-closed.card"));
        names.any(|name| name.exists())
    };
    let changes = json!([delete("held-until-closed.card", false)]);
    assert_eq!(apply(changes, cx), Ok(()));
    assert!(held() && !path("held-until-closed.card").exists());
    workspace.update_in(cx, |workspace, window, cx| {
        for view in workspace.modified_views(cx) {
            workspace.close_view(view, window, cx);
        }
        assert!(workspace.window_should_close(window, cx));
    });
    assert!(!held());
}

/// Does what the workspace does every `WATCH_INTERVAL` until `done` says so.
fn wait_until(
    workspace: &Entity<Workspace>,
    what: &str,
    cx: &mut gpui::VisualTestContext,
    done: &dyn Fn(&mut gpui::VisualTestContext) -> bool,
) {
    let start = std::time::Instant::now();
    loop {
        workspace.update(cx, |workspace, cx| {
            workspace.refresh_language_servers(cx);
            workspace.sync_documents(cx);
            workspace.tell_changed_files();
        });
        cx.run_until_parked();
        if done(cx) {
            return;
        }
        let waited = start.elapsed() < std::time::Duration::from_secs(20);
        assert!(waited, "timed out waiting for {what}");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

/// What a request to the files of this machine ends in: they answer at once.
fn at_once<T>(task: gpui::Task<Option<T>>) -> T {
    let answer = futures::FutureExt::now_or_never(task);
    answer
        .flatten()
        .expect("the files of this machine answer at once")
}

/// What became of a workspace edit on the files of this machine: they answer at once.
fn applied(told: futures::channel::oneshot::Receiver<Result<(), String>>) -> Result<(), String> {
    let answer = futures::FutureExt::now_or_never(told);
    answer
        .expect("the files of this machine answer at once")
        .unwrap()
}

/// What the user was told and has not dismissed.
fn told(cx: &mut gpui::VisualTestContext) -> Vec<String> {
    let center = cx.update(|_, cx| NotificationCenter::global(cx));
    center.read_with(cx, |center, _| {
        let texts = center.shown().map(|(_, shown)| shown.text.to_string());
        texts.collect()
    })
}

/// A project with `a.card` open, and `b.card` beside it, whose language server is started
/// with `args` and ready.
fn open_cards<'a>(
    name: &str,
    args: &[&str],
    cx: &'a mut TestAppContext,
) -> (
    TestFolder,
    Entity<Workspace>,
    Entity<Editor>,
    &'a mut gpui::VisualTestContext,
) {
    let files = ["app/cards.toml", "app/a.card", "app/b.card"];
    let folder = TestFolder::new(name, &files);
    let file = folder.0.join("app/a.card");
    std::fs::write(&file, "one\ntwo\n\n").unwrap();
    std::fs::write(folder.0.join("app/b.card"), "one more\n").unwrap();
    let (workspace, cx) = open_workspace(cx);
    let args: Vec<String> = args.iter().map(ToString::to_string).collect();
    cx.update(|_, cx| declare_card_server(&args, cx));
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap();
        workspace.open_file(&file, window, cx);
    });
    expect_project_roots(&workspace, &[("app", "cards/deck")], cx);
    let editor = workspace.read_with(cx, |workspace, cx| {
        let view = workspace.open_files[0].views[0];
        workspace.editor_of(view, cx).unwrap()
    });
    wait_until(&workspace, "the server", cx, &|cx| {
        workspace.read_with(cx, |workspace, _| {
            let mut servers = workspace.language_servers.iter();
            servers.any(|running| !running.documents.is_empty())
        })
    });
    (folder, workspace, editor, cx)
}

#[gpui::test]
fn rename_symbol_changes_a_name_in_every_file_as_one_step(cx: &mut TestAppContext) {
    let (folder, workspace, editor, cx) = open_cards("lsp-rename", &[], cx);
    let field = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, cx| workspace.rename_field_text(cx))
    };
    // The text of the open file, and of the other on disk.
    let state = |cx: &mut gpui::VisualTestContext| {
        let other = std::fs::read_to_string(folder.0.join("app/b.card")).unwrap();
        (
            editor.read_with(cx, |editor, _| editor.buffer().text()),
            other,
        )
    };
    let texts = |a: &str, b: &str| (a.to_string(), b.to_string());
    let before = texts("one\ntwo\n\n", "one more\n");
    let open_field = |keys: &str, cx: &mut gpui::VisualTestContext| {
        cx.simulate_keystrokes(keys);
        wait_until(&workspace, "the field", cx, &|cx| field(cx).is_some());
    };

    // The field has the name the server said, selected: typing replaces it. Escape
    // changes nothing, and the keyboard is the editor's again.
    open_field("cmd-up f2", cx);
    assert_eq!(field(cx).as_deref(), Some("one"));
    cx.simulate_input("été");
    assert_eq!(field(cx).as_deref(), Some("été"));
    cx.simulate_keystrokes("escape");
    assert_eq!((field(cx), state(cx)), (None, before.clone()));
    assert!(cx.update(|window, cx| editor.focus_handle(cx).is_focused(window)));

    // Enter renames in both files; one undo takes it back in both.
    open_field("shift-f6", cx);
    cx.simulate_input("été");
    cx.simulate_keystrokes("enter");
    assert_eq!(field(cx), None);
    let after = texts("été\ntwo\n\n", "été more\n");
    wait_until(&workspace, "the rename", cx, &|cx| state(cx) == after);
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(state(cx), before);
    assert_eq!(told(cx), [""; 0]);

    // What cannot be renamed, and a name the server does not take: the user is told why.
    cx.simulate_keystrokes("cmd-up down f2");
    wait_until(&workspace, "the refusal", cx, &|cx| told(cx).len() == 1);
    cx.simulate_keystrokes("down f2");
    wait_until(&workspace, "the second", cx, &|cx| told(cx).len() == 2);
    assert_eq!(field(cx), None);
    open_field("cmd-up f2", cx);
    cx.simulate_input("bad");
    cx.simulate_keystrokes("enter");
    wait_until(&workspace, "the third", cx, &|cx| told(cx).len() == 3);

    // An answer about a text that changed since is not used, in any file.
    open_field("f2", cx);
    cx.simulate_input("three");
    cx.simulate_keystrokes("enter cmd-down");
    cx.simulate_input("x");
    wait_until(&workspace, "the fourth", cx, &|cx| told(cx).len() == 4);
    assert_eq!(state(cx), texts("one\ntwo\n\nx", "one more\n"));
    let mut told = told(cx);
    told.sort();
    let expected = [
        "Nothing was renamed: the text changed meanwhile.",
        "There is nothing to rename here.",
        "bad is not a name",
        "not yours to rename",
    ];
    assert_eq!(told, expected);
}

#[gpui::test]
fn a_rename_is_previewed_and_only_what_is_ticked_is_made(cx: &mut TestAppContext) {
    let (folder, workspace, editor, cx) = open_cards("lsp-rename-preview", &[], cx);
    let rows = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, cx| workspace.preview_rows(cx))
    };
    let state = |cx: &mut gpui::VisualTestContext| {
        let other = std::fs::read_to_string(folder.0.join("app/b.card")).unwrap();
        let text = editor.read_with(cx, |editor, _| editor.buffer().text());
        (text, other)
    };
    let texts = |a: &str, b: &str| (a.to_string(), b.to_string());
    let before = texts("one\ntwo\n\n", "one more\n");
    // Types a new name in the field and leaves it with `keys`.
    let rename = |name: &str, keys: &str, cx: &mut gpui::VisualTestContext| {
        cx.simulate_keystrokes("cmd-up f2");
        wait_until(&workspace, "the field", cx, &|cx| {
            workspace.read_with(cx, |workspace, cx| {
                workspace.rename_field_text(cx).is_some()
            })
        });
        cx.simulate_input(name);
        cx.simulate_keystrokes(keys);
    };
    let preview = |cx: &mut gpui::VisualTestContext| {
        rename("uno", "shift-enter", cx);
        wait_until(&workspace, "the preview", cx, &|cx| rows(cx).is_some());
    };
    let separator = std::path::MAIN_SEPARATOR;
    let name = |file: &str| format!("app{separator}{file}");
    let list = |first: &str, second: &str| {
        let rows = [
            name("a.card"),
            format!("{first} 1: oneuno"),
            name("b.card"),
            format!("{second} 1: oneuno more"),
        ];
        Some(rows.to_vec())
    };

    // Shift+Enter shows the changes, all ticked, and makes none. Escape goes back to the
    // editor.
    preview(cx);
    assert_eq!(rows(cx), list("[x]", "[x]"));
    assert_eq!(state(cx), before);
    cx.simulate_keystrokes("escape");
    assert_eq!((rows(cx), state(cx)), (None, before.clone()));
    assert!(cx.update(|window, cx| editor.focus_handle(cx).is_focused(window)));

    // Space unticks a change, or those of a file. With none ticked, Enter does nothing.
    preview(cx);
    cx.simulate_keystrokes("down space");
    assert_eq!(rows(cx), list("[ ]", "[x]"));
    cx.simulate_keystrokes("down space enter");
    assert_eq!(rows(cx), list("[ ]", "[ ]"));
    // Enter makes those that are ticked, here by the mouse, which one undo takes back.
    let tick = cx.debug_bounds("preview-tick-1").unwrap().center();
    cx.simulate_click(tick, gpui::Modifiers::default());
    assert_eq!(rows(cx), list("[x]", "[ ]"));
    cx.simulate_keystrokes("enter");
    assert_eq!(rows(cx), None);
    assert_eq!(state(cx), texts("uno\ntwo\n\n", "one more\n"));
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(state(cx), before);
    // The button is the same as the key; all of it is one step too.
    preview(cx);
    let apply = cx.debug_bounds("preview-apply").unwrap().center();
    cx.simulate_click(apply, gpui::Modifiers::default());
    assert_eq!(state(cx), texts("uno\ntwo\n\n", "uno more\n"));
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(state(cx), before);
    assert_eq!(told(cx), [""; 0]);

    // A text that is not the one shown any more: nothing is made.
    preview(cx);
    std::fs::write(folder.0.join("app/b.card"), "one less\n").unwrap();
    cx.simulate_keystrokes("enter");
    assert_eq!(state(cx), texts("one\ntwo\n\n", "one less\n"));
    let said = told(cx);
    assert_eq!(said.len(), 1);
    assert!(
        said[0].contains("changed since they were shown"),
        "{said:?}"
    );

    // Changes in many files are shown even if it was not asked for.
    for file in 0..10 {
        let path = folder.0.join(format!("app/many{file}.card"));
        std::fs::write(path, "one\n").unwrap();
    }
    rename("many", "enter", cx);
    wait_until(&workspace, "the preview", cx, &|cx| rows(cx).is_some());
    assert_eq!(rows(cx).unwrap().len(), 24);
    assert_eq!(state(cx).0, before.0);
}

#[gpui::test]
fn a_renames_preview_offers_the_name_where_the_server_does_not_know_it(cx: &mut TestAppContext) {
    let (folder, workspace, editor, cx) = open_cards("rename-text-matches", &[], cx);
    cx.update(|_, cx| crate::grammars::know_rust(cx));
    let code = "// one or two\nfn one() { \"not someone, one\"; }\n";
    let before = [
        ("app/b.card", "one more\nand one\n"),
        ("app/code.rs", code),
        ("app/notes.md", "One, one and one_two\n"),
        // Not in the project the server is for.
        ("other.md", "one\n"),
    ];
    for (name, text) in before {
        std::fs::write(folder.0.join(name), text).unwrap();
    }
    let state = || before.map(|(name, _)| std::fs::read_to_string(folder.0.join(name)).unwrap());
    let before = before.map(|(_, text)| text.to_string());
    let rows = |cx: &mut gpui::VisualTestContext| {
        let rows = workspace.read_with(cx, |workspace, cx| workspace.preview_rows(cx));
        rows.unwrap_or_default()
    };
    let preview = |cx: &mut gpui::VisualTestContext| {
        cx.simulate_keystrokes("cmd-up f2");
        wait_until(&workspace, "the field", cx, &|cx| {
            workspace.read_with(cx, |workspace, cx| {
                workspace.rename_field_text(cx).is_some()
            })
        });
        cx.simulate_input("uno");
        cx.simulate_keystrokes("shift-enter");
        wait_until(&workspace, "the matches", cx, &|cx| {
            workspace.read_with(cx, |workspace, cx| workspace.preview_search_ended(cx))
        });
    };
    let name = |row: &str| row.replace('/', std::path::MAIN_SEPARATOR_STR);
    let servers = [
        "app/a.card",
        "[x] 1: oneuno",
        "app/b.card",
        "[x] 1: oneuno more",
    ]
    .map(name);
    let comments = [
        "-- Comments and strings",
        "app/code.rs",
        "[ ] 1: // oneuno or two",
        "[ ] 2: fn one() { \"not someone, oneuno\"; }",
    ]
    .map(name);
    let text = [
        "-- Text occurrences",
        "app/b.card",
        "[ ] 2: and oneuno",
        "app/notes.md",
        "[ ] 1: One, oneuno and one_two",
    ]
    .map(name);

    // After the server's changes come the matches, unticked: they are not made.
    preview(cx);
    assert_eq!(rows(cx), [&servers[..], &comments, &text].concat());
    cx.simulate_keystrokes("enter");
    let renamed = "uno more\nand one\n".to_string();
    assert_eq!(state()[0], renamed);
    assert_eq!(state()[1..], before[1..]);
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(state(), before);

    // In a narrow window there is room for the buttons, with the options under them.
    preview(cx);
    let before_resize = cx.update(|window, _| window.viewport_size());
    cx.simulate_resize(gpui::size(gpui::px(560.0), gpui::px(700.0)));
    cx.run_until_parked();
    let bounds = |selector, cx: &mut gpui::VisualTestContext| cx.debug_bounds(selector).unwrap();
    let (apply, cancel) = (bounds("preview-apply", cx), bounds("preview-cancel", cx));
    let option = bounds("preview-option-Text", cx);
    assert!(apply.right() <= cancel.left() && cancel.right() <= gpui::px(560.0));
    assert!(option.top() >= cancel.bottom() && option.right() <= gpui::px(560.0));
    cx.simulate_resize(before_resize);
    cx.simulate_keystrokes("escape");

    // An option leaves its group out, with what is ticked in it.
    preview(cx);
    let click = |selector: &'static str, cx: &mut gpui::VisualTestContext| {
        let place = cx.debug_bounds(selector).expect(selector).center();
        cx.simulate_click(place, gpui::Modifiers::default());
    };
    click("preview-tick-4", cx);
    assert_eq!(rows(cx)[6..8].join(" ").matches("[x]").count(), 2);
    click("preview-option-Comments", cx);
    assert_eq!(rows(cx), [&servers[..], &text].concat());
    // Those of a file the server changes too, and of one that it does not.
    click("preview-tick-4", cx);
    cx.simulate_keystrokes("enter");
    let chosen = [
        "uno more\nand uno\n",
        code,
        "One, uno and one_two\n",
        "one\n",
    ];
    assert_eq!(state(), chosen);
    editor.read_with(cx, |editor, _| {
        assert_eq!(editor.buffer().text(), "uno\ntwo\n\n")
    });
    // All of it is one step.
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(state(), before);
    editor.read_with(cx, |editor, _| {
        assert_eq!(editor.buffer().text(), "one\ntwo\n\n")
    });
    assert_eq!(told(cx), [""; 0]);

    // A file that changed since it was searched: nothing is made.
    preview(cx);
    click("preview-option-Comments", cx);
    click("preview-tick-4", cx);
    std::fs::write(folder.0.join("app/notes.md"), "not one\n").unwrap();
    cx.simulate_keystrokes("enter");
    assert_eq!(state()[0], before[0]);
    let said = told(cx);
    assert!(
        said.len() == 1 && said[0].contains("changed since they were shown"),
        "{said:?}"
    );
}

#[gpui::test]
fn a_preview_lists_the_files_to_create_and_rename(cx: &mut TestAppContext) {
    use serde_json::json;

    let (folder, workspace, _, cx) = open_cards("preview-files", &[], cx);
    let (server, uri) = workspace.read_with(cx, |workspace, _| {
        let running = &workspace.language_servers[0];
        (
            running.serial,
            running.documents[0].synced.uri().to_string(),
        )
    });
    let uri = |name: &str| uri.replace("a.card", name);
    let range = json!({"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 3}});
    let write = |name: &str, range: &serde_json::Value| {
        let edits = json!([{"range": range, "newText": "x"}]);
        json!({"textDocument": {"uri": uri(name), "version": null}, "edits": edits})
    };
    let start = json!({"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 0}});
    let changes = json!([
        {"kind": "create", "uri": uri("n.card")},
        write("n.card", &start),
        {"kind": "rename", "oldUri": uri("b.card"), "newUri": uri("c.card")},
        write("c.card", &range),
        {"kind": "create", "uri": uri("old.card")},
        {"kind": "delete", "uri": uri("old.card")},
    ]);
    let edit = xm_lsp::workspace_edit(json!({"documentChanges": changes})).unwrap();
    workspace
        .update_in(cx, |workspace, window, cx| {
            let edits = vec![(server, edit)];
            let shown =
                |_: &mut Workspace,
                 shown: crate::edit_preview::Shown,
                 _: &mut Window,
                 _: &mut gpui::Context<Workspace>| shown.map_err(|(why, _)| why);
            at_once(workspace.preview_edits(edits, "Try", None, window, cx, shown))
        })
        .unwrap();
    let separator = std::path::MAIN_SEPARATOR;
    let rows = workspace.read_with(cx, |workspace, cx| workspace.preview_rows(cx));
    let expected = [
        "Create app/n.card",
        "Rename app/b.card to app/c.card",
        "Create app/old.card",
        "Delete app/old.card",
        "app/n.card",
        "[x] 1: x",
        "app/c.card",
        "[x] 1: onex more",
    ];
    let expected = expected.map(|row| row.replace('/', &separator.to_string()));
    assert_eq!(rows.unwrap(), expected);
    // They are made though no change to a text is ticked: the files are then as they were,
    // and the new one is empty.
    cx.simulate_keystrokes("down down down down space down down space enter");
    let read = |name: &str| std::fs::read_to_string(folder.0.join("app").join(name)).ok();
    assert_eq!(read("n.card").as_deref(), Some(""));
    assert_eq!(read("c.card").as_deref(), Some("one more\n"));
    assert_eq!(read("b.card"), None);
}

#[gpui::test]
fn a_server_is_told_of_the_files_it_watches_that_change_on_disk(cx: &mut TestAppContext) {
    use serde_json::Value;

    let log = std::env::temp_dir().join(format!("xmide-watch-log-{}", std::process::id()));
    let _ = std::fs::remove_file(&log);
    let args = ["--watch", &format!("--log={}", log.display()) as &str];
    let (folder, workspace, _, cx) = open_cards("watched", &args, cx);
    // Each change it was told of: the name of the file, and the protocol's number of what
    // happened to it (created, changed, deleted).
    let heard = || -> Vec<(String, u64)> {
        let log = std::fs::read_to_string(&log).unwrap_or_default();
        let lines = log.lines().map(|line| serde_json::from_str(line).unwrap());
        let of_files = |it: &Value| it["method"] == "workspace/didChangeWatchedFiles";
        let changes = lines.filter(of_files).flat_map(|it| {
            let changes = it["params"]["changes"].as_array().unwrap();
            changes.clone()
        });
        let change = |it: Value| {
            let uri = it["uri"].as_str().unwrap();
            let name = uri.rsplit('/').next().unwrap().to_string();
            (name, it["type"].as_u64().unwrap())
        };
        changes.map(change).collect()
    };
    let hears = |name: &str, kind: u64, cx: &mut gpui::VisualTestContext| {
        wait_until(&workspace, &format!("{name} to be told"), cx, &|_| {
            heard().contains(&(name.to_string(), kind))
        });
    };
    let path = |name: &str| folder.0.join(name);
    // It may register later than it opens a document.
    wait_until(&workspace, "the registration", cx, &|cx| {
        workspace.read_with(cx, |workspace, _| workspace.language_servers[0].watches())
    });
    std::fs::write(path("app/b.card"), "two\n").unwrap();
    hears("b.card", 2, cx);
    std::fs::rename(path("app/b.card"), path("app/c.card")).unwrap();
    hears("b.card", 3, cx);
    hears("c.card", 1, cx);
    // Not of other files, nor of those outside its root. Nor of any once it does not want to.
    std::fs::write(path("app/notes.txt"), "").unwrap();
    std::fs::write(path("outside.card"), "").unwrap();
    std::fs::write(path("app/last.card"), "").unwrap();
    hears("last.card", 1, cx);
    wait_until(&workspace, "the end of it", cx, &|cx| {
        workspace.read_with(cx, |workspace, _| !workspace.language_servers[0].watches())
    });
    let others = ["notes.txt", "outside.card"];
    assert!(
        !heard()
            .iter()
            .any(|(name, _)| others.contains(&name.as_str()))
    );
    let _ = std::fs::remove_file(&log);
}

#[gpui::test]
fn renaming_a_file_updates_what_refers_to_it_as_one_step(cx: &mut TestAppContext) {
    use serde_json::{Value, json};

    let log = std::env::temp_dir().join(format!("xmide-moves-log-{}", std::process::id()));
    let _ = std::fs::remove_file(&log);
    let args = [
        "--file-operations",
        &format!("--log={}", log.display()) as &str,
    ];
    let (folder, workspace, editor, cx) = open_cards("file-moves", &args, cx);
    let explorer = explorer_of(&workspace, cx);
    let root = std::fs::canonicalize(&folder.0).unwrap();
    let rows = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, cx| workspace.preview_rows(cx))
    };
    let state = |cx: &mut gpui::VisualTestContext| {
        let read = |name: &str| std::fs::read_to_string(root.join("app").join(name)).ok();
        let text = editor.read_with(cx, |editor, _| editor.buffer().text());
        (text, read("b.card"), read("c.card"))
    };
    let selected =
        |cx: &mut gpui::VisualTestContext| explorer.read_with(cx, |e, cx| e.selected_label(cx));
    // What it was told of files that were renamed, by their names.
    let renamed = || -> Vec<(String, String)> {
        let name = |uri: &Value| {
            uri.as_str()
                .unwrap()
                .rsplit('/')
                .next()
                .unwrap()
                .to_string()
        };
        let log = std::fs::read_to_string(&log).unwrap_or_default();
        let lines = log.lines().map(|line| serde_json::from_str(line).unwrap());
        let told = lines.filter(|it: &Value| it["method"] == json!("workspace/didRenameFiles"));
        told.map(|it| {
            let file = &it["params"]["files"][0];
            (name(&file["oldUri"]), name(&file["newUri"]))
        })
        .collect()
    };
    let hears = |count: usize, cx: &mut gpui::VisualTestContext| {
        wait_until(&workspace, "the server to hear", cx, &|_| {
            renamed().len() == count
        });
    };
    // The selected entry of the Explorer gets a new name, typed in its place.
    let rename = |name: &str, cx: &mut gpui::VisualTestContext| {
        explorer.update_in(cx, |explorer, window, _| explorer.focus_tree(window));
        cx.dispatch_action(RenameEntry);
        cx.simulate_keystrokes("cmd-a backspace");
        cx.simulate_input(name);
        cx.simulate_keystrokes("enter");
    };
    let one = |text: &str| Some(text.to_string());
    let before = ("one\ntwo\n\n".to_string(), one("one more\n"), None);
    let after = ("new\ntwo\n\n".to_string(), None, one("new more\n"));

    cx.simulate_click(explorer_row(0), Modifiers::default());
    cx.simulate_keystrokes("down down");
    assert_eq!(selected(cx).as_deref(), Some("b.card"));

    // What would change is shown first, the move with it; cancelled, nothing is done.
    let separator = std::path::MAIN_SEPARATOR.to_string();
    let expected = [
        "Rename app/b.card to app/c.card",
        "app/a.card",
        "[x] 1: onenew",
        "app/c.card",
        "[x] 1: onenew more",
    ];
    let expected = expected.map(|row| row.replace('/', &separator)).to_vec();
    rename("c.card", cx);
    wait_until(&workspace, "the preview", cx, &|cx| rows(cx).is_some());
    assert_eq!(rows(cx), Some(expected));
    assert_eq!(state(cx), before);
    cx.simulate_keystrokes("escape");
    assert_eq!((rows(cx), state(cx)), (None, before.clone()));
    assert_eq!(renamed(), []);

    // Applied, the file moves and the texts change. The tree shows it, and the server hears.
    rename("c.card", cx);
    wait_until(&workspace, "the preview", cx, &|cx| rows(cx).is_some());
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(state(cx), after);
    assert_eq!(selected(cx).as_deref(), Some("c.card"));
    hears(1, cx);
    // It is one step to undo and to redo, which the server hears of too.
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(state(cx), before);
    hears(2, cx);
    cx.simulate_keystrokes("shift-cmd-z");
    assert_eq!(state(cx), after);
    hears(3, cx);
    let names = |from: &str, to: &str| (from.to_string(), to.to_string());
    let (there, back) = (names("b.card", "c.card"), names("c.card", "b.card"));
    assert_eq!(renamed(), [there.clone(), back, there]);
    assert_eq!(told(cx), [""; 0]);

    // A folder with nothing to change in other files is just moved, and stays open.
    cx.simulate_click(explorer_row(0), Modifiers::default());
    cx.simulate_click(explorer_row(0), Modifiers::default());
    rename("deck", cx);
    wait_until(&workspace, "the folder", cx, &|_| {
        root.join("deck/c.card").is_file()
    });
    assert_eq!(rows(cx), None);
    assert_eq!(
        explorer_rows(&explorer, cx),
        ["deck/", "  a.card", "  c.card", "  cards.toml"]
    );
    let _ = std::fs::remove_file(&log);
}

#[gpui::test]
fn the_settings_say_what_a_move_does_with_what_refers_to_the_file(cx: &mut TestAppContext) {
    use serde_json::{Value, json};

    let log = std::env::temp_dir().join(format!("xmide-move-setting-log-{}", std::process::id()));
    let _ = std::fs::remove_file(&log);
    let home = TestFolder::new("move-setting-user", &["settings.toml"]);
    let settings = home.0.join("settings.toml");
    let set = |value: &str| {
        let text = format!("explorer.update_references_on_move = \"{value}\"\n");
        std::fs::write(&settings, text).unwrap();
    };
    set("apply");
    cx.update(|cx| {
        let mut registry = xm_settings::SettingsRegistry::default();
        crate::register_file_move_settings(&mut registry).unwrap();
        init_settings(registry, Some(settings.clone()), cx);
    });
    let args = [
        "--file-operations",
        &format!("--log={}", log.display()) as &str,
    ];
    let (folder, workspace, editor, cx) = open_cards("move-setting", &args, cx);
    let root = std::fs::canonicalize(&folder.0).unwrap();
    // A file that names the other as text, which no server knows of.
    std::fs::write(root.join("app/notes.txt"), "see b.card\n").unwrap();
    let state = |cx: &mut gpui::VisualTestContext| {
        let read = |name: &str| std::fs::read_to_string(root.join("app").join(name)).ok();
        let text = editor.read_with(cx, |editor, _| editor.buffer().text());
        (text, read("b.card"), read("c.card"), read("notes.txt"))
    };
    // How many times the server was told of a move. Its log has no requests.
    let heard = || {
        let log = std::fs::read_to_string(&log).unwrap_or_default();
        let lines = log.lines().map(|line| serde_json::from_str(line).unwrap());
        let told = lines.filter(|it: &Value| it["method"] == json!("workspace/didRenameFiles"));
        told.count()
    };
    // Whether the move was made at once, with nobody asked.
    let go = |from: &str, to: &str, cx: &mut gpui::VisualTestContext| {
        let (from, to) = (root.join("app").join(from), root.join("app").join(to));
        workspace.update_in(cx, |workspace, window, cx| {
            let moved = workspace
                .move_path(from.clone(), to, from.is_dir(), window, cx)
                .unwrap();
            matches!(moved, crate::file_moves::Moved::Done(_))
        })
    };
    let shown = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, cx| workspace.preview_rows(cx).is_some())
    };
    let one = |text: &str| Some(text.to_string());
    let notes = one("see b.card\n");
    let before = (
        "one\ntwo\n\n".to_string(),
        one("one more\n"),
        None,
        notes.clone(),
    );
    let after = (
        "new\ntwo\n\n".to_string(),
        None,
        one("new more\n"),
        notes.clone(),
    );

    // Apply: the changes of the server and the move, with nothing shown, as one step. What
    // names the file as text is left alone.
    assert!(!go("b.card", "c.card", cx), "the server is asked");
    wait_until(&workspace, "the move", cx, &|_| {
        root.join("app/c.card").is_file()
    });
    assert_eq!((state(cx), shown(cx)), (after.clone(), false));
    wait_until(&workspace, "the server to hear", cx, &|_| heard() == 1);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.focus_active_tab(window, cx)
    });
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(state(cx), before);
    wait_until(&workspace, "the server to hear", cx, &|_| heard() == 2);

    // Never: the file moves at once, the server is not asked, and is told.
    set("never");
    cx.executor().advance_clock(xm_settings::READ_INTERVAL);
    cx.run_until_parked();
    assert!(go("b.card", "c.card", cx), "nobody is asked");
    let moved = (before.0.clone(), None, one("one more\n"), notes.clone());
    assert_eq!((state(cx), shown(cx)), (moved, false));
    wait_until(&workspace, "the server to hear", cx, &|_| heard() == 3);

    // Preview, which is also what a value that is not one of the three leaves it at.
    assert!(go("c.card", "b.card", cx));
    set("always");
    cx.executor().advance_clock(xm_settings::READ_INTERVAL);
    cx.run_until_parked();
    assert!(!go("b.card", "c.card", cx));
    wait_until(&workspace, "the preview", cx, &|cx| shown(cx));
    assert!(root.join("app/b.card").is_file());
    wait_until(&workspace, "the server to hear", cx, &|_| heard() == 4);
    let _ = std::fs::remove_file(&log);
}

#[gpui::test]
fn a_move_offers_what_names_the_file(cx: &mut TestAppContext) {
    let files = ["docs/guide.md", "docs/more/x", "src/a.txt", "plain/b.txt"];
    let folder = TestFolder::new("move-mentions", &files);
    let root = std::fs::canonicalize(&folder.0).unwrap();
    let path = |name: &str| root.join(name);
    let readme = "See docs/guide.md and guide.md.\nNot guide or guide_md.\n";
    std::fs::write(path("README"), readme).unwrap();
    std::fs::write(path("docs/guide.md"), "This is guide.md\n").unwrap();
    let (workspace, cx) = open_workspace(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&root, window, cx).unwrap();
        workspace.open_file(path("README"), window, cx);
    });
    let explorer = explorer_of(&workspace, cx);
    let go = |from: &str, to: &str, cx: &mut gpui::VisualTestContext| {
        let (from, to) = (path(from), path(to));
        workspace.update_in(cx, |workspace, window, cx| {
            workspace
                .move_path(from.clone(), to, from.is_dir(), window, cx)
                .unwrap();
        });
        cx.run_until_parked();
    };
    let rows = |cx: &mut gpui::VisualTestContext| {
        let rows = workspace.read_with(cx, |workspace, cx| workspace.preview_rows(cx));
        rows.unwrap_or_default()
    };
    let read = |name: &str| std::fs::read_to_string(path(name)).ok();
    let open_text = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, cx| {
            let document = workspace.document_of(&path("README"), cx).unwrap();
            document.read(cx).buffer().text()
        })
    };
    let name = |row: &str| row.replace('/', std::path::MAIN_SEPARATOR_STR);

    // Another name: what has the old one is shown first, with nothing ticked.
    go("docs/guide.md", "docs/help.md", cx);
    let expected = [
        name("Rename docs/guide.md to docs/help.md"),
        "-- Text occurrences".into(),
        "README".into(),
        "[ ] 1: See docs/guide.mdhelp.md and guide.md.".into(),
        "[ ] 1: See docs/guide.md and guide.mdhelp.md.".into(),
        name("docs/guide.md"),
        "[ ] 1: This is guide.mdhelp.md".into(),
    ];
    assert_eq!(rows(cx), expected);
    assert!(path("docs/guide.md").exists());
    // Cancelled, the file stays.
    cx.simulate_keystrokes("escape");
    assert!(path("docs/guide.md").exists() && rows(cx).is_empty());

    // All of it ticked, in the file itself too, in one step with the move.
    go("docs/guide.md", "docs/help.md", cx);
    cx.simulate_keystrokes("down space enter");
    cx.run_until_parked();
    assert_eq!(read("docs/guide.md"), None);
    assert_eq!(read("docs/help.md").as_deref(), Some("This is help.md\n"));
    let changed = readme.replace("guide.md", "help.md");
    assert_eq!(open_text(cx), changed);
    explorer.update_in(cx, |explorer, window, _| explorer.focus_tree(window));
    cx.simulate_keystrokes("cmd-z");
    cx.run_until_parked();
    let before = Some("This is guide.md\n");
    assert_eq!(read("docs/guide.md").as_deref(), before);
    assert_eq!((read("docs/help.md"), open_text(cx)), (None, readme.into()));

    // Another folder: its name is the same, its path is not. Nothing ticked, it moves.
    go("docs/guide.md", "docs/more/guide.md", cx);
    let expected = [
        name("Rename docs/guide.md to docs/more/guide.md"),
        "-- Text occurrences".into(),
        "README".into(),
        "[ ] 1: See docs/guide.mddocs/more/guide.md and guide.md.".into(),
    ];
    assert_eq!(rows(cx), expected);
    cx.simulate_keystrokes("enter");
    assert_eq!(read("docs/more/guide.md").as_deref(), before);
    assert_eq!(open_text(cx), readme);

    // A file that nothing names, and a folder, are just moved.
    go("plain/b.txt", "plain/c.txt", cx);
    assert!(path("plain/c.txt").exists() && rows(cx).is_empty());
    go("docs", "papers", cx);
    assert!(path("papers/more/guide.md").exists() && rows(cx).is_empty());
    assert_eq!(told(cx), [""; 0]);
}

#[gpui::test]
fn a_file_moved_with_the_servers_changes_offers_what_else_names_it(cx: &mut TestAppContext) {
    let (folder, workspace, _, cx) = open_cards("move-mentions-lsp", &["--file-operations"], cx);
    let root = std::fs::canonicalize(&folder.0).unwrap();
    std::fs::write(root.join("app/notes.md"), "b.card is one\n").unwrap();
    // Not in the project of the file.
    std::fs::write(root.join("other.md"), "b.card\n").unwrap();
    workspace.update_in(cx, |workspace, window, cx| {
        let (from, to) = (root.join("app/b.card"), root.join("app/c.card"));
        workspace
            .move_path(from.clone(), to, from.is_dir(), window, cx)
            .unwrap();
    });
    wait_until(&workspace, "the matches", cx, &|cx| {
        workspace.read_with(cx, |workspace, cx| workspace.preview_search_ended(cx))
    });
    let rows = workspace.read_with(cx, |workspace, cx| workspace.preview_rows(cx));
    let expected = [
        "Rename app/b.card to app/c.card",
        "app/a.card",
        "[x] 1: onenew",
        "app/c.card",
        "[x] 1: onenew more",
        "-- Text occurrences",
        "app/notes.md",
        "[ ] 1: b.cardc.card is one",
    ];
    let expected = expected.map(|row| row.replace('/', std::path::MAIN_SEPARATOR_STR));
    assert_eq!(rows.unwrap(), expected);
    let place = cx.debug_bounds("preview-tick-5").unwrap().center();
    cx.simulate_click(place, Modifiers::default());
    cx.simulate_keystrokes("enter");
    let read = |name: &str| std::fs::read_to_string(root.join(name)).unwrap();
    assert_eq!(read("app/c.card"), "new more\n");
    assert_eq!(read("app/notes.md"), "c.card is one\n");
    assert_eq!(read("other.md"), "b.card\n");
}

#[gpui::test]
fn moves_are_undone_and_redone_in_the_explorer(cx: &mut TestAppContext) {
    let files = ["docs/guide.md", "notes.txt", "todo.txt"];
    let folder = TestFolder::new("explorer-undo", &files);
    let (workspace, cx) = open_workspace(cx);
    let explorer = explorer_of(&workspace, cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap()
    });
    let rows = |cx: &mut gpui::VisualTestContext| explorer_rows(&explorer, cx);
    let selected =
        |cx: &mut gpui::VisualTestContext| explorer.read_with(cx, |e, cx| e.selected_label(cx));
    // `todo.txt` is open, with something typed in it.
    cx.simulate_click(explorer_row(2), Modifiers::default());
    cx.run_until_parked();
    let editor = workspace.read_with(cx, |workspace, cx| {
        let view = workspace.open_files[0].views[0];
        workspace.editor_of(view, cx).unwrap()
    });
    editor.update(cx, |editor, cx| {
        let edit = [(0..0, "typed")];
        editor
            .document()
            .clone()
            .update(cx, |document, cx| document.replace(&edit, cx));
    });

    // `docs` is renamed, and then `notes.txt` moved into it.
    cx.simulate_click(explorer_row(0), Modifiers::default());
    cx.dispatch_action(RenameEntry);
    cx.simulate_keystrokes("cmd-a backspace");
    cx.simulate_input("texts");
    cx.simulate_keystrokes("enter");
    drag_explorer_row(2, explorer_row(0), cx);
    let last = ["texts/", "  guide.md", "  notes.txt", "todo.txt"];
    assert_eq!(rows(cx), last);

    // The last first. The tree shows each where it goes, and it is selected.
    cx.dispatch_action(xm_editor::Undo);
    let renamed = ["texts/", "  guide.md", "notes.txt", "todo.txt"];
    assert_eq!(rows(cx), renamed);
    assert_eq!(selected(cx).as_deref(), Some("notes.txt"));
    cx.dispatch_action(xm_editor::Undo);
    let first = ["docs/", "  guide.md", "notes.txt", "todo.txt"];
    assert_eq!(rows(cx), first);
    // With no more to undo nothing is done, to the tab that is open neither.
    cx.dispatch_action(xm_editor::Undo);
    assert_eq!(rows(cx), first);
    let text = editor.read_with(cx, |editor, _| editor.buffer().text());
    assert_eq!(text, "typed");
    cx.dispatch_action(xm_editor::Redo);
    assert_eq!(rows(cx), renamed);
    cx.dispatch_action(xm_editor::Redo);
    assert_eq!(rows(cx), last);
    assert!(folder.0.join("texts/notes.txt").is_file());

    // In a name being typed it is the name's. Another move ends what there was to redo.
    cx.dispatch_action(xm_editor::Undo);
    cx.dispatch_action(RenameEntry);
    cx.simulate_input("n");
    cx.dispatch_action(xm_editor::Undo);
    assert_eq!(rows(cx)[2], "[notes.txt]");
    cx.simulate_input("n");
    cx.simulate_keystrokes("enter");
    let other = ["texts/", "  guide.md", "n.txt", "todo.txt"];
    assert_eq!(rows(cx), other);
    cx.dispatch_action(xm_editor::Redo);
    assert_eq!(rows(cx), other);

    // Something is where it would go back to: nothing is done, and the user is told.
    std::fs::write(folder.0.join("notes.txt"), "mine").unwrap();
    cx.dispatch_action(xm_editor::Undo);
    let said = told(cx);
    assert_eq!(said.len(), 1);
    assert!(said[0].starts_with("Nothing was undone") && said[0].ends_with("already."));
    let mine = std::fs::read_to_string(folder.0.join("notes.txt"));
    assert_eq!(mine.unwrap(), "mine");
    assert!(folder.0.join("n.txt").is_file());
}

#[gpui::test]
fn a_move_is_undone_with_its_changes_though_no_file_is_open(cx: &mut TestAppContext) {
    let (folder, workspace, _, cx) = open_cards("undo-closed", &["--file-operations"], cx);
    let explorer = explorer_of(&workspace, cx);
    let state = || {
        let read = |name: &str| std::fs::read_to_string(folder.0.join("app").join(name)).ok();
        ["a.card", "b.card", "c.card"].map(read)
    };
    let some = |text: &str| Some(text.to_string());
    let before = [some("one\ntwo\n\n"), some("one more\n"), None];
    let after = [some("new\ntwo\n\n"), None, some("new more\n")];
    cx.simulate_click(explorer_row(0), Modifiers::default());
    cx.simulate_keystrokes("down down");
    cx.dispatch_action(RenameEntry);
    cx.simulate_keystrokes("cmd-a backspace");
    cx.simulate_input("c.card");
    cx.simulate_keystrokes("enter");
    wait_until(&workspace, "the preview", cx, &|cx| {
        workspace.read_with(cx, |workspace, cx| workspace.preview_rows(cx).is_some())
    });
    cx.simulate_keystrokes("enter");
    // The open file it changed is saved and closed.
    cx.simulate_keystrokes("cmd-s");
    cx.run_until_parked();
    cx.simulate_keystrokes("cmd-w");
    cx.run_until_parked();
    assert_ne!(active_tab(&workspace, cx).0, "a.card");
    assert_eq!(state(), after);

    let focus = |cx: &mut gpui::VisualTestContext| {
        explorer.update_in(cx, |explorer, window, _| explorer.focus_tree(window))
    };
    focus(cx);
    cx.dispatch_action(xm_editor::Undo);
    assert_eq!(state(), before);
    cx.dispatch_action(xm_editor::Redo);
    assert_eq!(state(), after);
    assert_eq!(told(cx), [""; 0]);

    // A file it changed is changed again: nothing is undone in any.
    std::fs::write(folder.0.join("app/a.card"), "mine\n").unwrap();
    cx.dispatch_action(xm_editor::Undo);
    assert_eq!(state(), [some("mine\n"), None, some("new more\n")]);
    let said = told(cx);
    assert_eq!(said.len(), 1);
    assert!(said[0].contains("a.card changed since"), "{said:?}");
}

#[gpui::test]
fn a_file_moves_though_the_server_does_not_say_what_to_change(cx: &mut TestAppContext) {
    let (folder, workspace, editor, cx) = open_cards("moves-alone", &["--file-operations"], cx);
    let explorer = explorer_of(&workspace, cx);
    let there = |name: &str| folder.0.join("app").join(name).is_file();
    cx.simulate_click(explorer_row(0), Modifiers::default());
    cx.simulate_keystrokes("down down");
    let rename = |name: &str, cx: &mut gpui::VisualTestContext| {
        explorer.update_in(cx, |explorer, window, _| explorer.focus_tree(window));
        cx.dispatch_action(RenameEntry);
        cx.simulate_keystrokes("cmd-a backspace");
        cx.simulate_input(name);
        cx.simulate_keystrokes("enter");
    };

    // It refuses: the user is told why.
    rename("bad.card", cx);
    wait_until(&workspace, "the move", cx, &|_| there("bad.card"));
    let said = told(cx);
    assert_eq!(said.len(), 1);
    assert!(said[0].contains("bad is not a name"), "{said:?}");
    // It says nothing: the file waits, but not for long.
    rename("late.card", cx);
    cx.run_until_parked();
    assert!(there("bad.card") && !there("late.card"));
    cx.executor().advance_clock(crate::file_moves::PATIENCE);
    cx.run_until_parked();
    assert!(there("late.card"));
    assert!(told(cx).iter().any(|said| said.contains("in time")));
    // Something is there by the time the wait is over: it is not written over.
    rename("bad.card", cx);
    wait_until(&workspace, "the move", cx, &|_| there("bad.card"));
    rename("late.card", cx);
    std::fs::write(folder.0.join("app/late.card"), "mine\n").unwrap();
    cx.executor().advance_clock(crate::file_moves::PATIENCE);
    cx.run_until_parked();
    let said = told(cx);
    assert!(
        said.last().unwrap().contains("could not be moved"),
        "{said:?}"
    );
    let mine = std::fs::read_to_string(folder.0.join("app/late.card"));
    assert_eq!(mine.unwrap(), "mine\n");
    assert!(there("bad.card"));
    // None of it changed a text.
    let text = editor.read_with(cx, |editor, _| editor.buffer().text());
    assert_eq!(text, "one\ntwo\n\n");
}

#[gpui::test]
fn rename_symbol_takes_the_word_at_the_cursor_if_the_server_names_none(cx: &mut TestAppContext) {
    let (_folder, workspace, _, cx) = open_cards("lsp-rename-word", &["--no-prepare"], cx);
    let field = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, cx| workspace.rename_field_text(cx))
    };
    // Where the name ends, it is still the name at the cursor.
    cx.simulate_keystrokes("cmd-up down end f2");
    assert_eq!(field(cx).as_deref(), Some("two"));
    // Leaving the field by another way than its keys closes it too. The focus is only
    // followed in the window in front.
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.focus_active_tab(window, cx)
    });
    cx.run_until_parked();
    assert_eq!(field(cx), None);
    cx.simulate_keystrokes("down f2");
    assert_eq!(field(cx), None);
    assert_eq!(told(cx), ["There is nothing to rename here."]);
}

#[gpui::test]
fn rename_symbol_says_when_the_server_does_not_rename(cx: &mut TestAppContext) {
    let (folder, workspace, _, cx) = open_cards("lsp-no-rename", &["--no-rename"], cx);
    cx.simulate_keystrokes("cmd-up f2");
    let refused = "The language server of Cards does not rename symbols.";
    assert_eq!(told(cx), [refused]);
    // A file that is no server's.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_file(folder.0.join("app/cards.toml"), window, cx)
    });
    cx.simulate_keystrokes("f2");
    let mut told = told(cx);
    told.sort();
    assert_eq!(
        told,
        ["No language server is ready for this file.", refused]
    );
}

#[gpui::test]
fn hover_on_a_diagnostic_says_it_above_what_the_server_answers(cx: &mut TestAppContext) {
    let folder = TestFolder::new("diagnostic-hover", &["app/cards.toml", "app/a.card"]);
    let file = folder.0.join("app/a.card");
    std::fs::write(&file, "héllo wörld\nsecond line\n").unwrap();
    let (workspace, cx) = open_workspace(cx);
    cx.update(|_, cx| declare_card_server(&["--diagnose".to_owned()], cx));
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap();
        workspace.open_file(&file, window, cx);
    });
    expect_project_roots(&workspace, &[("app", "cards/deck")], cx);
    let editor = workspace.read_with(cx, |workspace, cx| {
        let view = workspace.open_files[0].views[0];
        workspace.editor_of(view, cx).unwrap()
    });

    // Waits until `done` says so, doing meanwhile what the workspace does every
    // `WATCH_INTERVAL`.
    let wait = |what: &str,
                cx: &mut gpui::VisualTestContext,
                done: &dyn Fn(&mut gpui::VisualTestContext) -> bool| {
        let start = std::time::Instant::now();
        loop {
            workspace.update(cx, |workspace, cx| {
                workspace.refresh_language_servers(cx);
                workspace.sync_documents(cx);
            });
            cx.run_until_parked();
            if done(cx) {
                return;
            }
            let waited = start.elapsed() < std::time::Duration::from_secs(20);
            assert!(waited, "timed out waiting for {what}");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    };
    let shown =
        |cx: &mut gpui::VisualTestContext| editor.read_with(cx, |editor, _| editor.hover_text());
    // The server found an error in `él` and a warning in `se`.
    wait("the diagnostics", cx, &|cx| {
        workspace.read_with(cx, |workspace, _| {
            workspace.diagnostics_of(&file).len() == 2
        })
    });

    // On the error: it is said, with what found it, and the server's answer comes under it.
    cx.simulate_keystrokes("cmd-up right");
    cx.simulate_keystrokes("cmd-k cmd-i");
    wait("the answer", cx, &|cx| {
        shown(cx).is_some_and(|it| it.contains("hover"))
    });
    let both = "fake: an error\n\nhover at 0:1\n```card\ncode\n```";
    assert_eq!(shown(cx).as_deref(), Some(both));

    // On the warning, of the line this server is slow on: it is said before the answer.
    cx.simulate_keystrokes("escape down");
    cx.simulate_keystrokes("cmd-k cmd-i");
    assert_eq!(shown(cx).as_deref(), Some("fake: a warning"));

    // Off it, only the server has something to say.
    cx.simulate_keystrokes("escape up cmd-right");
    cx.simulate_keystrokes("cmd-k cmd-i");
    wait("the answer", cx, &|cx| shown(cx).is_some());
    let alone = "hover at 0:11\n```card\ncode\n```";
    assert_eq!(shown(cx).as_deref(), Some(alone));
}

#[gpui::test]
fn breakpoints_follow_edits_and_renames_and_come_back_with_the_folder(cx: &mut TestAppContext) {
    use std::path::Path;
    use xm_project::Breakpoint;
    let folder = TestFolder::new("breakpoints", &["a.txt", "b.txt"]);
    let sessions = TestFolder::new("breakpoints-store", &[]);
    let (a, b, c) = (
        folder.0.join("a.txt"),
        folder.0.join("b.txt"),
        folder.0.join("c.txt"),
    );
    std::fs::write(&a, "one\ntwo\nthree\nfour\n").unwrap();
    let (workspace, cx) = open_workspace(cx);
    cx.update(|_, cx| cx.set_global(SessionStore(sessions.0.clone())));
    cx.update(|_, cx| allow_breakpoints_in(".txt", cx));
    let open_folder = |workspace: &Entity<Workspace>, cx: &mut gpui::VisualTestContext| {
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_folder(&folder.0, window, cx).unwrap()
        });
        cx.run_until_parked();
    };
    // Where the breakpoints of a file are, and where its gutter shows them.
    let lines = |workspace: &Entity<Workspace>, file: &Path, cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, cx| {
            let kept = workspace.breakpoints().in_file(file).iter();
            let kept: Vec<_> = kept.map(|(_, breakpoint)| breakpoint.line).collect();
            let shown = workspace.document_of(file, cx).map(|document| {
                let markers = document.read(cx).gutter_markers(BREAKPOINT_MARKERS);
                markers.iter().map(|marker| marker.line).collect::<Vec<_>>()
            });
            (kept, shown)
        })
    };
    let edit = |workspace: &Entity<Workspace>,
                file: &Path,
                range: std::ops::Range<usize>,
                text: &str,
                cx: &mut gpui::VisualTestContext| {
        workspace.update(cx, |workspace, cx| {
            let document = workspace.document_of(file, cx).unwrap();
            document.update(cx, |document, cx| document.replace(&[(range, text)], cx));
        });
        cx.run_until_parked();
    };

    // Set while the file is closed and while it is open; the gutter shows them once open.
    open_folder(&workspace, cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.set_breakpoint(&a, Breakpoint::at(1), cx);
        workspace.set_breakpoint(&b, Breakpoint::at(0), cx);
        workspace.open_file(&a, window, cx);
        let conditional = Breakpoint {
            enabled: false,
            condition: Some("n > 2".into()),
            ..Breakpoint::at(2)
        };
        workspace.set_breakpoint(&a, conditional, cx);
    });
    assert_eq!(lines(&workspace, &a, cx), (vec![1, 2], Some(vec![1, 2])));
    assert_eq!(lines(&workspace, &b, cx), (vec![0], None));

    // Lines typed above push them down; joining their two lines leaves one.
    edit(&workspace, &a, 0..0, "zero\n", cx);
    assert_eq!(lines(&workspace, &a, cx), (vec![2, 3], Some(vec![2, 3])));
    edit(&workspace, &a, 12..13, "", cx);
    assert_eq!(lines(&workspace, &a, cx), (vec![2], Some(vec![2])));

    // Renamed, the file keeps them; so does what is written down for the folder.
    std::fs::rename(&a, &c).unwrap();
    workspace.update(cx, |workspace, cx| workspace.move_open_files(&a, &c, cx));
    assert_eq!(lines(&workspace, &c, cx), (vec![2], Some(vec![2])));
    assert_eq!(lines(&workspace, &a, cx), (vec![], None));
    let saved = xm_project::Session::load(&sessions.0, &folder.0).unwrap();
    let saved = saved.breakpoints.into_iter();
    let saved: Vec<_> = saved
        .map(|saved| (saved.file, saved.breakpoint.line))
        .collect();
    assert_eq!(saved, [(b.clone(), 0), (c.clone(), 2)]);

    // The IDE starts again: they are back, and drawn in the file that opens again.
    let (again, cx) = cx.add_window_view(Workspace::new);
    open_folder(&again, cx);
    assert_eq!(lines(&again, &c, cx), (vec![2], Some(vec![2])));
    assert_eq!(lines(&again, &b, cx), (vec![0], None));
    // Removed, it is gone from the gutter too.
    again.update(cx, |workspace, cx| {
        let id = workspace.breakpoints().in_file(&c)[0].0;
        workspace.remove_breakpoint(id, cx);
    });
    assert_eq!(lines(&again, &c, cx), (vec![], Some(vec![])));
}

#[gpui::test]
fn a_new_text_saved_as_a_file_has_breakpoints_that_follow_it(cx: &mut TestAppContext) {
    use xm_project::Breakpoint;
    let folder = TestFolder::new("breakpoint-save-as", &["b.txt"]);
    let (a, b) = (folder.0.join("a.txt"), folder.0.join("b.txt"));
    let (workspace, cx) = open_workspace(cx);
    cx.update(|_, cx| allow_breakpoints_in(".txt", cx));
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap();
        // Of a file that is written over, they are there already.
        workspace.set_breakpoint(&b, Breakpoint::at(1), cx);
    });
    // The text shown, whether it has the lane for breakpoints, and their lines in it.
    let shown = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        workspace.read_with(cx, |workspace, cx| {
            let view = workspace.pane().read(cx).active_view().unwrap().entity_id();
            let editor = workspace.editor_of(view, cx).unwrap();
            let document = editor.read(cx).document().read(cx);
            let markers = document.gutter_markers(BREAKPOINT_MARKERS).iter();
            let lines: Vec<_> = markers.map(|marker| marker.line).collect();
            (document.gutter_ghost(BREAKPOINT_MARKERS).is_some(), lines)
        })
    };
    let kept = |file: &std::path::Path, cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, _| {
            let kept = workspace.breakpoints().in_file(file).iter();
            kept.map(|(_, breakpoint)| breakpoint.line)
                .collect::<Vec<_>>()
        })
    };
    let save_as = |file: &std::path::Path, cx: &mut gpui::VisualTestContext| {
        cx.simulate_keystrokes("cmd-s");
        cx.simulate_new_path_selection(|_| Some(file.to_path_buf()));
    };

    cx.simulate_keystrokes("cmd-n");
    cx.simulate_input("one\ntwo\n");
    assert_eq!(shown(cx), (false, vec![]));
    save_as(&a, cx);
    assert_eq!(shown(cx), (true, vec![]));

    // They follow the text, as in a file that was opened.
    workspace.update(cx, |workspace, cx| {
        workspace.set_breakpoint(&a, Breakpoint::at(1), cx)
    });
    cx.simulate_keystrokes("cmd-up");
    cx.simulate_input("zero\n");
    assert_eq!(shown(cx), (true, vec![2]));
    assert_eq!(kept(&a, cx), [2]);

    cx.simulate_keystrokes("cmd-n");
    cx.simulate_input("three\nfour\n");
    save_as(&b, cx);
    assert_eq!(shown(cx), (true, vec![1]));
    cx.simulate_keystrokes("cmd-up");
    cx.simulate_input("two\n");
    assert_eq!(kept(&b, cx), [2]);
}

/// Makes files whose names end in `ending` files of a language a debugger can stop in, as
/// a plugin called `test` would.
fn allow_breakpoints_in(ending: &'static str, cx: &mut App) {
    let matches = move |name: &str| name.ends_with(ending).then_some(ending.len());
    cx.default_global::<LanguageIdRegistry>()
        .register("test", "plain", matches);
    cx.default_global::<BreakpointLanguages>()
        .register("test", "plain");
}

#[gpui::test]
fn breakpoints_are_toggled_in_the_gutter_and_with_a_key_where_a_debugger_allows(
    cx: &mut TestAppContext,
) {
    use std::path::Path;
    use xm_editor::{GutterPlace, MarkerIcon};
    use xm_project::{BreakpointState, DebugSessionId};
    let folder = TestFolder::new("breakpoint-toggle", &["a.txt", "b.md"]);
    let (a, b) = (folder.0.join("a.txt"), folder.0.join("b.md"));
    std::fs::write(&a, "one\ntwo\nthree\n").unwrap();
    let (workspace, cx) = open_workspace(cx);
    cx.update(|_, cx| allow_breakpoints_in(".txt", cx));
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap();
        workspace.open_file(&b, window, cx);
        workspace.open_file(&a, window, cx);
    });
    cx.run_until_parked();
    // The markers of a file's gutter: line, shape and whether in the breakpoint colour.
    let shown = |file: &Path, cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, cx| {
            let document = workspace.document_of(file, cx).unwrap();
            let markers = document.read(cx).gutter_markers(BREAKPOINT_MARKERS);
            let marker = |marker: &xm_editor::GutterMarker| {
                (
                    marker.line,
                    marker.look.icon.clone(),
                    marker.look.color == xm_theme::Color::Breakpoint,
                )
            };
            markers.iter().map(marker).collect::<Vec<_>>()
        })
    };
    let said = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, cx| {
            let center = NotificationCenter::global(cx).read(cx);
            let texts = center.shown().map(|(_, shown)| shown.text.to_string());
            texts.collect::<Vec<_>>()
        })
    };
    let click = |line: usize, cx: &mut gpui::VisualTestContext| {
        let place = GutterPlace {
            owner: BREAKPOINT_MARKERS,
            line,
        };
        workspace.update(cx, |workspace, cx| {
            let view = workspace.pane().read(cx).active_view().unwrap().entity_id();
            let editor = workspace.editor_of(view, cx).unwrap();
            editor.update(cx, |_, cx| {
                cx.emit(EditorEvent::GutterClicked(place.clone()))
            });
        });
        cx.run_until_parked();
    };

    // A click in the lane puts one on the line, the key one on the cursor's line (the
    // first); another click or press takes it away.
    click(2, cx);
    cx.simulate_keystrokes("f9");
    assert_eq!(
        shown(&a, cx),
        [(2, MarkerIcon::Dot, true), (0, MarkerIcon::Dot, true)]
    );
    click(2, cx);
    assert_eq!(shown(&a, cx), [(0, MarkerIcon::Dot, true)]);
    assert!(said(cx).is_empty());

    // While something is debugged it is hollow until confirmed; not enabled, it is grey.
    let session = DebugSessionId(1);
    let id = workspace.update(cx, |workspace, cx| {
        let id = workspace.breakpoints().in_file(&a)[0].0;
        workspace.breakpoints_mut().begin_session(session);
        workspace.breakpoints_mut().stops_in(session, &a);
        workspace.refresh_breakpoints(cx);
        id
    });
    assert_eq!(shown(&a, cx), [(0, MarkerIcon::Ring, true)]);
    workspace.update(cx, |workspace, cx| {
        let verified = BreakpointState::Verified { line: 0 };
        workspace.breakpoints_mut().set_state(session, id, verified);
        workspace.refresh_breakpoints(cx);
    });
    assert_eq!(shown(&a, cx), [(0, MarkerIcon::Dot, true)]);
    workspace.update(cx, |workspace, cx| {
        let disabled = xm_project::Breakpoint {
            enabled: false,
            ..xm_project::Breakpoint::at(0)
        };
        workspace.set_breakpoint(&a, disabled, cx);
    });
    assert_eq!(shown(&a, cx), [(0, MarkerIcon::Dot, false)]);

    // A file no debugger can stop in has none, and the key says why.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_file(&b, window, cx)
    });
    cx.simulate_keystrokes("f9");
    assert_eq!(shown(&b, cx), []);
    assert_eq!(
        said(cx),
        ["No installed debugger can stop in this kind of file."]
    );

    // The plugin goes: its files show none, and keep them for when it is back.
    cx.update(|_, cx| {
        cx.global_mut::<BreakpointLanguages>()
            .unregister_owner("test")
    });
    cx.run_until_parked();
    assert_eq!(shown(&a, cx), []);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_file(&a, window, cx)
    });
    cx.simulate_keystrokes("f9");
    assert_eq!(
        said(cx)[1],
        "No installed debugger can stop in plain files."
    );
    cx.update(|_, cx| {
        cx.default_global::<BreakpointLanguages>()
            .register("test", "plain")
    });
    cx.run_until_parked();
    assert_eq!(shown(&a, cx), [(0, MarkerIcon::Dot, false)]);
}

#[gpui::test]
fn a_breakpoints_condition_hit_count_and_log_message_are_typed_under_its_line(
    cx: &mut TestAppContext,
) {
    use xm_editor::{GutterPlace, MarkerIcon};
    let folder = TestFolder::new("breakpoint-options", &["a.txt"]);
    let a = folder.0.join("a.txt");
    std::fs::write(&a, "one\ntwo\nthree\n").unwrap();
    let (workspace, cx) = open_workspace(cx);
    cx.update(|_, cx| allow_breakpoints_in(".txt", cx));
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap();
        workspace.open_file(&a, window, cx);
    });
    cx.run_until_parked();
    let editor = workspace.read_with(cx, |workspace, cx| {
        let view = workspace.pane().read(cx).active_view().unwrap().entity_id();
        workspace.editor_of(view, cx).unwrap()
    });
    // The breakpoints of the file, and how the gutter draws them.
    let kept = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, _| {
            let kept = workspace.breakpoints().in_file(&a).iter();
            kept.map(|(_, breakpoint)| breakpoint.clone())
                .collect::<Vec<_>>()
        })
    };
    let drawn = |cx: &mut gpui::VisualTestContext| {
        let document = editor.read_with(cx, |editor, _| editor.document().clone());
        document.read_with(cx, |document, _| {
            let markers = document.gutter_markers(BREAKPOINT_MARKERS).iter();
            let look = |marker: &xm_editor::GutterMarker| {
                let says = marker.look.tooltip.as_ref().map(ToString::to_string);
                (marker.look.icon.clone(), says.unwrap_or_default())
            };
            markers.map(look).collect::<Vec<_>>()
        })
    };
    let field_line = |cx: &mut gpui::VisualTestContext| {
        editor.read_with(cx, |editor, _| editor.line_with_view())
    };

    // A right-click in the lane of the second line: the menu is about that line.
    let place = GutterPlace {
        owner: BREAKPOINT_MARKERS,
        line: 1,
    };
    editor.update(cx, |_, cx| {
        cx.emit(EditorEvent::GutterMenuRequested(place.clone()))
    });
    cx.run_until_parked();
    let labels = workspace.read_with(cx, |workspace, cx| workspace.breakpoint_menu_labels(cx));
    let expected = [
        "Add Breakpoint",
        "Edit Condition...",
        "Edit Hit Count...",
        "Edit Log Message...",
    ];
    assert_eq!(labels.unwrap(), expected);
    // Edit Condition: a field under the line; what is entered makes the breakpoint.
    cx.simulate_keystrokes("down down enter");
    assert_eq!(field_line(cx), Some(1));
    cx.simulate_input("n > 2");
    cx.simulate_keystrokes("enter");
    assert_eq!(field_line(cx), None);
    let conditional = xm_project::Breakpoint {
        condition: Some("n > 2".into()),
        ..xm_project::Breakpoint::at(1)
    };
    assert_eq!(kept(cx), std::slice::from_ref(&conditional));
    assert_eq!(
        drawn(cx),
        [(MarkerIcon::Glyph("◉".into()), "Condition: n > 2".into())]
    );

    // The keyboard is back in the editor, on that line: the command finds it. Escape
    // leaves things as they were.
    cx.dispatch_action(EditBreakpointHitCount);
    cx.simulate_input("3");
    cx.simulate_keystrokes("escape");
    assert_eq!(
        (field_line(cx), kept(cx)),
        (None, vec![conditional.clone()])
    );
    // A log message makes it a logpoint; the field starts with what is set.
    cx.dispatch_action(EditBreakpointLogMessage);
    cx.simulate_input("n is {n}");
    cx.simulate_keystrokes("enter");
    let says = "Condition: n > 2 · Log message: n is {n}";
    assert_eq!(drawn(cx), [(MarkerIcon::Glyph("◆".into()), says.into())]);
    cx.dispatch_action(EditBreakpointLogMessage);
    cx.simulate_input("!");
    cx.simulate_keystrokes("enter");
    assert_eq!(kept(cx)[0].log_message.as_deref(), Some("n is {n}!"));
    // Emptied, the option is gone; the breakpoint stays.
    cx.dispatch_action(EditBreakpointLogMessage);
    cx.simulate_keystrokes("cmd-a backspace enter");
    assert_eq!(kept(cx), [conditional]);

    // Now the menu offers to remove it.
    editor.update(cx, |_, cx| {
        cx.emit(EditorEvent::GutterMenuRequested(place.clone()))
    });
    cx.run_until_parked();
    let labels = workspace.read_with(cx, |workspace, cx| workspace.breakpoint_menu_labels(cx));
    assert_eq!(labels.unwrap()[0], "Remove Breakpoint");
    cx.simulate_keystrokes("down enter");
    assert_eq!(kept(cx), []);
    // Nothing typed in the fields, nor their enter, went into the file's text.
    let text = editor.read_with(cx, |editor, _| editor.buffer().text());
    assert_eq!(text, "one\ntwo\nthree\n");
}

#[gpui::test]
fn a_language_server_has_an_output_channel_with_what_it_prints(cx: &mut TestAppContext) {
    let folder = TestFolder::new("lsp-output", &["app/cards.toml", "app/a.card"]);
    let file = folder.0.join("app/a.card");
    let (workspace, cx) = open_workspace(cx);
    // This one logs a lot, answers the greeting and dies.
    let args = ["--flood".to_owned(), "--crash".to_owned()];
    cx.update(|_, cx| declare_card_server(&args, cx));
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap();
        workspace.open_file(&file, window, cx);
    });
    expect_project_roots(&workspace, &[("app", "cards/deck")], cx);
    // (title, text) of each channel.
    let channels = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, cx| {
            let channels = cx.default_global::<OutputChannels>();
            let shown = |(id, title): (&SharedString, &SharedString)| {
                (title.to_string(), channels.text(id).unwrap())
            };
            channels.iter().map(shown).collect::<Vec<_>>()
        })
    };

    let start = std::time::Instant::now();
    loop {
        workspace.update(cx, |workspace, cx| workspace.refresh_language_servers(cx));
        cx.run_until_parked();
        let servers = workspace.read_with(cx, |workspace, _| workspace.language_servers());
        if matches!(&servers[..], [server] if server.state == LanguageServerState::Failed) {
            break;
        }
        // Its channel is there from its start.
        assert_eq!(channels(cx).len(), servers.len());
        let waited = start.elapsed() < std::time::Duration::from_secs(20);
        assert!(waited, "timed out waiting for the server to die");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }

    // Everything it printed, then how it ended; still there though the server is not.
    let line = "a line of the log that nobody will read\n";
    let mut text = line.repeat(100 * 1024 / line.len());
    text.push_str("the fake server crashes\n\n[The language server exited with code 3.]\n");
    let all = channels(cx);
    let [(title, shown)] = &all[..] else {
        panic!("not one channel: {} of them", all.len());
    };
    assert_eq!(title, "Cards: card-ls in app");
    assert!(
        *shown == text,
        "the end of it: {:?}",
        &shown[shown.len() - 200..]
    );

    // It goes with the server, when the workspace lets go of it.
    workspace.update(cx, |workspace, cx| workspace.stop_language_servers(cx));
    assert!(channels(cx).is_empty());
}

#[cfg(unix)]
#[gpui::test]
fn the_new_terminal_command_opens_terminals_in_the_open_folder(cx: &mut TestAppContext) {
    use std::{
        cell::RefCell,
        rc::Rc,
        time::{Duration, Instant},
    };

    let folder = TestFolder::new("terminal-folder", &["a.txt"]);
    let (workspace, cx) = open_workspace(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap();
        // Hidden: the panel is not built until the command asks for it.
        if workspace.bottom_dock.is_visible() {
            workspace.toggle_bottom_dock(cx);
        }
    });
    let built = Rc::new(RefCell::new(None));
    let panel = built.clone();
    cx.update(|_, cx| {
        let registry = cx.default_global::<BottomPanelRegistry>();
        let build = move |workspace, _: &mut Window, cx: &mut App| {
            let shell = (
                "/bin/sh".to_owned(),
                vec!["-c".to_owned(), "pwd -P; cat".to_owned()],
            );
            let view = cx.new(|cx| crate::TerminalPanel::new(workspace, shell, cx));
            *panel.borrow_mut() = Some(view.clone());
            view.into()
        };
        registry
            .register("terminal", "Terminal", xm_icons::Icon::Info, build)
            .unwrap();
        cx.refresh_windows();
    });
    let terminals = |cx: &mut gpui::VisualTestContext| {
        let panel = built.borrow().clone().expect("the panel is built");
        panel.read_with(cx, |panel, _| (panel.titles().len(), panel.active()))
    };

    // The command shows the panel, which comes with its first terminal.
    cx.dispatch_action(crate::NewTerminal);
    assert!(workspace.read_with(cx, |workspace, _| workspace.bottom_dock.is_visible()));
    assert_eq!(terminals(cx), (1, 0));

    let expected = folder.0.canonicalize().unwrap();
    let end = Instant::now() + Duration::from_secs(10);
    loop {
        cx.run_until_parked();
        let panel = built.borrow().clone();
        let text = panel.map(|panel| panel.read_with(cx, |panel, _| panel.text()));
        let text = text.unwrap_or_default();
        if text.lines().next() == Some(&*expected.to_string_lossy()) {
            break;
        }
        assert!(
            Instant::now() < end,
            "the shell is not in the folder, it shows:\n{text}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }

    // From then on it opens another terminal each time.
    cx.dispatch_action(crate::NewTerminal);
    assert_eq!(terminals(cx), (2, 1));
}

#[gpui::test]
fn the_breakpoints_view_lists_them_by_file_and_enables_removes_and_opens_them(
    cx: &mut TestAppContext,
) {
    use xm_project::{Breakpoint, BreakpointShown, BreakpointState, DebugSessionId};
    let folder = TestFolder::new("breakpoints-view", &["a.txt", "sub/b.txt"]);
    // Spelled as the project spells its folder, as the files opened from it are.
    let root = folder.0.canonicalize().unwrap();
    let (a, b) = (root.join("a.txt"), root.join("sub/b.txt"));
    std::fs::write(&a, "one\ntwo\nthree\nfour\n").unwrap();
    let (workspace, cx) = open_workspace(cx);
    cx.update(|_, cx| allow_breakpoints_in(".txt", cx));
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap();
        workspace.select_panel(&DebugPanel::ID.into(), cx);
    });
    cx.run_until_parked();
    let panel = workspace.read_with(cx, |workspace, _| {
        let view = workspace.panel_view(DebugPanel::ID).unwrap().clone();
        view.downcast::<DebugPanel>().unwrap()
    });
    // What the view lists: file, line, what the breakpoint says and how it stands.
    let rows = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        let rows = panel.read_with(cx, |panel, cx| panel.rows(cx));
        let row = |row: BreakpointRow| (row.file, row.line, row.says, row.shown);
        rows.into_iter().map(row).collect::<Vec<_>>()
    };
    let click = |selector: &'static str, cx: &mut gpui::VisualTestContext| {
        let bounds = cx.debug_bounds(selector).expect("the view shows it");
        cx.simulate_click(bounds.center(), gpui::Modifiers::default());
    };
    let row = |file: &str, line, says: &str, shown| (file.to_owned(), line, says.to_owned(), shown);
    let (verified, unverified, disabled) = (
        BreakpointShown::Verified,
        BreakpointShown::Unverified,
        BreakpointShown::Disabled,
    );
    assert_eq!(rows(cx), []);

    // By file, from the project's folder, and in a file by line, each with its condition.
    let session = DebugSessionId(1);
    workspace.update(cx, |workspace, cx| {
        workspace.set_breakpoint(&b, Breakpoint::at(0), cx);
        workspace.set_breakpoint(&a, Breakpoint::at(2), cx);
        let conditional = Breakpoint {
            condition: Some("x > 1".into()),
            ..Breakpoint::at(1)
        };
        let id = workspace.set_breakpoint(&a, conditional, cx);
        // While something is debugged, only what it confirmed is verified.
        workspace.breakpoints_mut().begin_session(session);
        for file in [&a, &b] {
            workspace.breakpoints_mut().stops_in(session, file);
        }
        let state = BreakpointState::Verified { line: 1 };
        workspace.breakpoints_mut().set_state(session, id, state);
        workspace.refresh_breakpoints(cx);
    });
    let b_name = std::path::Path::new("sub").join("b.txt");
    let b_name = b_name.to_str().unwrap();
    assert_eq!(
        rows(cx),
        [
            row("a.txt", 1, "Condition: x > 1", verified),
            row("a.txt", 2, "", unverified),
            row(b_name, 0, "", unverified),
        ]
    );
    assert!(cx.debug_bounds("breakpoint-verified-0").is_some());
    assert!(cx.debug_bounds("breakpoint-unverified-1").is_some());
    workspace.update(cx, |workspace, cx| {
        workspace.breakpoints_mut().end_session(session);
        workspace.refresh_breakpoints(cx);
    });

    // The box disables one and enables it again; the actions do it to all.
    click("breakpoint-check-1", cx);
    let shown = |cx: &mut gpui::VisualTestContext| {
        let rows = rows(cx).into_iter();
        rows.map(|(_, _, _, shown)| shown).collect::<Vec<_>>()
    };
    assert_eq!(shown(cx), [verified, disabled, verified]);
    assert!(cx.debug_bounds("breakpoint-disabled-1").is_some());
    click("breakpoint-check-1", cx);
    assert_eq!(shown(cx), [verified; 3]);
    click("breakpoints-disable-all", cx);
    assert_eq!(shown(cx), [disabled; 3]);
    click("breakpoints-enable-all", cx);
    assert_eq!(shown(cx), [verified; 3]);
    // Its condition is kept through it.
    assert_eq!(rows(cx)[0].2, "Condition: x > 1");

    // A click on a row opens the file with the cursor on the line.
    click("breakpoint-row-1", cx);
    cx.run_until_parked();
    workspace.update(cx, |workspace, cx| {
        assert!(workspace.has_tab(&a, cx));
        let view = workspace.pane().read(cx).active_view().unwrap().entity_id();
        let editor = workspace.editor_of(view, cx).unwrap();
        let editor = editor.read(cx);
        let cursor = editor.buffer().offset_to_point(editor.selection().head());
        assert_eq!(cursor.unwrap().line, 2);
        // The gutter of the open file shows the same breakpoints.
        let document = workspace.document_of(&a, cx).unwrap();
        assert_eq!(
            document.read(cx).gutter_markers(BREAKPOINT_MARKERS).len(),
            2
        );
    });

    // An edit above moves the breakpoints, and the view with them.
    workspace.update(cx, |workspace, cx| {
        let document = workspace.document_of(&a, cx).unwrap();
        document.update(cx, |document, cx| document.replace(&[(0..0, "zero\n")], cx));
    });
    let lines = |cx: &mut gpui::VisualTestContext| {
        let rows = rows(cx).into_iter();
        rows.map(|(_, line, _, _)| line).collect::<Vec<_>>()
    };
    assert_eq!(lines(cx), [2, 3, 0]);

    // The button removes one, Remove All the rest.
    click("breakpoint-remove-0", cx);
    assert_eq!(lines(cx), [3, 0]);
    click("breakpoints-remove-all", cx);
    assert_eq!(rows(cx), []);
    workspace.read_with(cx, |workspace, _| {
        assert_eq!(workspace.breakpoints().files().count(), 0);
    });
}

#[gpui::test]
fn decorators_are_told_of_their_open_files_and_draw_on_the_version_they_saw(
    cx: &mut TestAppContext,
) {
    use std::{cell::RefCell, rc::Rc};
    use xm_editor::{DecorationClicked, DecorationOwner, InlineText, LineText, RangeDecoration};

    let folder = TestFolder::new("decorators", &["a.txt", "b.md"]);
    let (a, b) = (folder.0.join("a.txt"), folder.0.join("b.md"));
    std::fs::write(&a, "one\ntwo\n").unwrap();
    let (workspace, cx) = open_workspace(cx);
    let heard = Rc::new(RefCell::new(Vec::new()));
    cx.update(|_, cx| {
        let heard = heard.clone();
        let decorates = |path: &std::path::Path, _: Option<&str>| {
            path.extension().is_some_and(|extension| extension == "txt")
        };
        // The lines on screen have a test of their own.
        let tell = move |id, news, _: &mut App| {
            if !matches!(news, DocumentNews::Visible { .. }) {
                heard.borrow_mut().push((id, news));
            }
        };
        let registry = cx.default_global::<DecoratorRegistry>();
        registry.register("acme.blame", decorates, tell);
    });
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap();
        workspace.open_file(&b, window, cx);
        workspace.open_file(&a, window, cx);
    });
    cx.run_until_parked();
    let document = workspace.read_with(cx, |workspace, cx| workspace.document_of(&a, cx).unwrap());
    let version = |cx: &mut gpui::VisualTestContext| document.read_with(cx, |d, _| d.version());
    let text = |version, text: &str| DocumentNews::Text {
        version,
        text: text.into(),
    };

    // Only its own file, opened once however often the files are looked over.
    workspace.update(cx, |workspace, cx| workspace.sync_decorators(cx));
    let first = version(cx);
    let opened = DocumentNews::Opened {
        path: a.clone(),
        language: None,
    };
    assert_eq!(heard.take(), [(1, opened), (1, text(first, "one\ntwo\n"))]);

    // A set for the text as it is: drawn, what does not fit left out, under the
    // decorator's name and the set's.
    let set_owner = |name: &str| DecorationOwner {
        order: 100,
        name: format!("acme.blame:{name}").into(),
    };
    let blame = |line, action: Option<&'static str>| LineText {
        line,
        text: "Ana".into(),
        color: None,
        hover: None,
        action: action.map(Into::into),
        at_cursor: false,
    };
    let set = |cx: &mut gpui::VisualTestContext, version: u64| {
        let range = |range| RangeDecoration {
            range,
            style: Default::default(),
            hover: Some("a word".into()),
        };
        let inline = |offset| InlineText {
            offset,
            text: "!".into(),
            color: None,
            hover: None,
            action: None,
        };
        let decorations = DocumentDecorations {
            ranges: vec![
                range(0..3),
                range(4..99),
                range(std::ops::Range { start: 6, end: 5 }),
            ],
            line_texts: vec![blame(1, Some("who")), blame(7, None)],
            inline_texts: vec![inline(3), inline(40)],
            markers: Vec::new(),
        };
        cx.update(|_, cx| set_decorations("acme.blame", 1, version, "blame", decorations, cx));
    };
    let drawn = |cx: &mut gpui::VisualTestContext| {
        document.read_with(cx, |document, _| {
            let owner = set_owner("blame");
            let ranges = document.range_decorations(&owner).iter();
            let ranges: Vec<_> = ranges.map(|d| (d.range.start, d.range.end)).collect();
            let lines = document.line_texts(&owner).iter();
            let lines: Vec<_> = lines.map(|text| text.line).collect();
            let inline = document.inline_texts(&owner).iter();
            (
                ranges,
                lines,
                inline.map(|text| text.offset).collect::<Vec<_>>(),
            )
        })
    };
    set(cx, first);
    assert_eq!(drawn(cx), (vec![(0, 3)], vec![1], vec![3]));

    // An edit: the decorator is sent the new text, the decorations follow the edit, and a
    // set for the text it saw before is dropped.
    document.update(cx, |document, cx| document.replace(&[(0..0, "zero\n")], cx));
    workspace.update(cx, |workspace, cx| workspace.sync_decorators(cx));
    let second = version(cx);
    assert_eq!(heard.take(), [(1, text(second, "zero\none\ntwo\n"))]);
    assert_eq!(drawn(cx), (vec![(5, 8)], vec![2], vec![8]));
    set(cx, first);
    assert_eq!(drawn(cx), (vec![(5, 8)], vec![2], vec![8]));
    set(cx, second);
    assert_eq!(drawn(cx), (vec![(0, 3)], vec![1], vec![3]));
    // Nor is one for a document that is not the decorator's, or not open.
    cx.update(|_, cx| {
        let other = || DocumentDecorations {
            line_texts: vec![blame(0, None)],
            ..Default::default()
        };
        set_decorations("acme.other", 1, second, "blame", other(), cx);
        set_decorations("acme.blame", 2, second, "blame", other(), cx);
    });
    assert_eq!(drawn(cx).1, [1]);

    // A click on a text with an action goes to its decorator, with the action.
    let editor = workspace.read_with(cx, |workspace, cx| {
        workspace.editors_of_document(&document, cx).remove(0)
    });
    let clicked = DecorationClicked {
        owner: set_owner("blame"),
        action: "who".into(),
    };
    editor.update(cx, |_, cx| cx.emit(clicked));
    cx.run_until_parked();
    assert_eq!(heard.take(), [(1, DocumentNews::Action("who".into()))]);

    // A set taken away; then the file renamed: closed, and opened as another document.
    set(cx, second);
    cx.update(|_, cx| clear_decorations("acme.blame", 1, "blame", cx));
    assert_eq!(drawn(cx), (vec![], vec![], vec![]));
    set(cx, second);
    let renamed = folder.0.join("a.md");
    let at = workspace.read_with(cx, |workspace, _| {
        let of_a = |file: &crate::file_tab::OpenFile| file.path == a;
        workspace.open_files.iter().position(of_a).unwrap()
    });
    workspace.update(cx, |workspace, cx| {
        workspace.open_files[at].path = renamed.clone();
        workspace.sync_decorators(cx);
    });
    assert_eq!(heard.take(), [(1, DocumentNews::Closed)]);
    assert_eq!(drawn(cx), (vec![], vec![], vec![]));
    workspace.update(cx, |workspace, cx| {
        workspace.open_files[at].path = a.clone();
        workspace.sync_decorators(cx);
    });
    assert_eq!(heard.borrow()[0].0, 2);

    // A decorator that is gone takes what it drew with it and is told nothing more.
    heard.take();
    let again = DocumentDecorations {
        line_texts: vec![blame(0, None)],
        ..Default::default()
    };
    cx.update(|_, cx| set_decorations("acme.blame", 2, second, "blame", again, cx));
    assert_eq!(drawn(cx).1, [0]);
    cx.update(|_, cx| unregister_decorator("acme.blame", cx));
    assert_eq!(drawn(cx).1, Vec::<usize>::new());
    workspace.update(cx, |workspace, cx| workspace.sync_decorators(cx));
    assert!(heard.borrow().is_empty());
}

#[gpui::test]
fn a_decorators_markers_share_a_lane_and_its_documents_close_with_the_window(
    cx: &mut TestAppContext,
) {
    use std::{cell::RefCell, rc::Rc};
    use xm_editor::{GutterMarker, GutterPlace, MarkerIcon, MarkerLook, MarkerOwner};

    let folder = TestFolder::new("decorator-markers", &["a.txt"]);
    let a = folder.0.join("a.txt");
    std::fs::write(&a, "one\ntwo\ntri\n").unwrap();
    let (workspace, cx) = open_workspace(cx);
    let heard = Rc::new(RefCell::new(Vec::new()));
    cx.update(|_, cx| {
        let heard = heard.clone();
        let tell = move |_, news, _: &mut App| heard.borrow_mut().push(news);
        let registry = cx.default_global::<DecoratorRegistry>();
        registry.register("acme.cover", |_, _| true, tell);
    });
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap();
        workspace.open_file(&a, window, cx);
    });
    cx.run_until_parked();
    let document = workspace.read_with(cx, |workspace, cx| workspace.document_of(&a, cx).unwrap());
    let editor = workspace.read_with(cx, |workspace, cx| {
        let view = workspace.open_files[0].views[0];
        workspace.editor_of(view, cx).unwrap()
    });
    let owner = MarkerOwner {
        order: 100,
        name: "acme.cover".into(),
    };

    let set = |name: &str, markers: &[(usize, &'static str)], cx: &mut gpui::VisualTestContext| {
        let marker = |&(line, action): &(usize, &'static str)| {
            let look = MarkerLook {
                icon: MarkerIcon::Dot,
                color: xm_theme::Color::Text,
                tooltip: None,
            };
            let action = (!action.is_empty()).then(|| action.into());
            (GutterMarker { line, look }, action)
        };
        let decorations = DocumentDecorations {
            markers: markers.iter().map(marker).collect(),
            ..Default::default()
        };
        let version = document.read_with(cx, |document, _| document.version());
        cx.update(|_, cx| set_decorations("acme.cover", 1, version, name, decorations, cx));
    };
    let lines = |cx: &mut gpui::VisualTestContext| {
        let lane = owner.clone();
        document.read_with(cx, |document, _| {
            let markers = document.gutter_markers(lane).iter();
            markers.map(|marker| marker.line).collect::<Vec<_>>()
        })
    };
    let click = |line, cx: &mut gpui::VisualTestContext| {
        heard.borrow_mut().clear();
        let place = GutterPlace {
            owner: owner.clone(),
            line,
        };
        editor.update(cx, |_, cx| cx.emit(EditorEvent::GutterClicked(place)));
        cx.run_until_parked();
        heard.take()
    };
    let action = |action: &'static str| DocumentNews::Action(action.into());

    // Both sets are in the one lane; what is past the end is left out.
    set("hit", &[(0, "first"), (9, "past")], cx);
    set("missed", &[(1, ""), (2, "third")], cx);
    assert_eq!(lines(cx), [0, 1, 2]);
    assert_eq!(click(0, cx), [action("first")]);
    assert_eq!(click(1, cx), []);
    assert_eq!(click(2, cx), [action("third")]);

    // A set replaced after an edit leaves the other's markers where the edit put them.
    document.update(cx, |document, cx| document.replace(&[(0..0, "new\n")], cx));
    cx.run_until_parked();
    set("hit", &[(0, "newer"), (2, "also")], cx);
    assert_eq!(lines(cx), [0, 2, 2, 3]);
    assert_eq!(click(3, cx), [action("third")]);
    // Of two on a line the first is the one drawn and clicked.
    assert_eq!(click(2, cx), [action("also")]);

    cx.update(|_, cx| clear_decorations("acme.cover", 1, "hit", cx));
    assert_eq!(lines(cx), [2, 3]);
    assert_eq!(click(3, cx), [action("third")]);

    // Closing the window closes the document for its decorator, with what it drew.
    document.update(cx, |document, cx| document.undo(cx));
    cx.run_until_parked();
    heard.borrow_mut().clear();
    cx.update(|window, cx| {
        workspace.update(cx, |workspace, cx| {
            assert!(workspace.window_should_close(window, cx));
        })
    });
    assert_eq!(heard.take(), [DocumentNews::Closed]);
    assert!(lines(cx).is_empty());
}

#[gpui::test]
fn decorators_are_told_the_lines_on_screen_of_their_documents(cx: &mut TestAppContext) {
    use std::{cell::RefCell, rc::Rc};

    let folder = TestFolder::new("decorator-lines", &["a.txt"]);
    let a = folder.0.join("a.txt");
    // Lines 0 to 300, the last one empty.
    std::fs::write(&a, "line\n".repeat(300)).unwrap();
    let (workspace, cx) = open_workspace(cx);
    let heard = Rc::new(RefCell::new(Vec::new()));
    cx.update(|_, cx| {
        let heard = heard.clone();
        let tell = move |id, news, _: &mut App| {
            if let DocumentNews::Visible { first, last } = news {
                heard.borrow_mut().push((id, first, last));
            }
        };
        let registry = cx.default_global::<DecoratorRegistry>();
        registry.register("acme.cover", |_, _| true, tell);
    });
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap();
        workspace.open_file(&a, window, cx);
    });
    // Nothing is known before the editor is drawn.
    assert!(heard.borrow().is_empty());
    // What the upkeep does every moment.
    let told = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        workspace.update(cx, |workspace, cx| workspace.sync_decorators(cx));
        heard.take()
    };
    let active_editor = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, cx| {
            let view = workspace.pane().read(cx).active_view().unwrap().clone();
            view.downcast::<Editor>().unwrap()
        })
    };

    // The top of the file, said once.
    let top = told(cx);
    let [(1, 0, bottom)] = top[..] else {
        panic!("{top:?}");
    };
    assert!(bottom > 0 && bottom < 300);
    assert_eq!(told(cx), []);

    // A second tab on the same lines changes nothing; scrolled to the end, the document
    // is on screen from the top of one tab to the bottom of the other.
    let first = active_editor(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.split_active_tab(Direction::Right, window, cx);
    });
    assert_eq!(told(cx), []);
    let second = active_editor(cx);
    assert_ne!(first, second);
    second.update(cx, |editor, cx| editor.scroll_to_end(cx));
    assert_eq!(told(cx), [(1, 0, 300)]);

    // Both at the end: only the last lines.
    first.update(cx, |editor, cx| editor.scroll_to_end(cx));
    let end = told(cx);
    let [(1, from, 300)] = end[..] else {
        panic!("{end:?}");
    };
    assert!(from > bottom);
    assert_eq!(told(cx), []);
}

#[gpui::test]
fn a_debug_session_starts_on_the_active_file_and_ends_with_its_adapter(cx: &mut TestAppContext) {
    use std::{cell::RefCell, rc::Rc};
    use xm_project::{Breakpoint, BreakpointShown};

    let folder = TestFolder::new(
        "debug-session",
        &["app/cards.toml", "app/a.card", "notes.txt"],
    );
    let (card, notes) = (folder.0.join("app/a.card"), folder.0.join("notes.txt"));
    let (workspace, cx) = open_workspace(cx);
    // What the configuration was asked to make its arguments of: (file, root).
    let asked = Rc::new(RefCell::new(Vec::new()));
    let declare = |args: &[&str], cx: &mut gpui::VisualTestContext| {
        let asked = asked.clone();
        let arguments: DebugArguments = Rc::new(move |value_of| {
            let (file, root) = (value_of("file"), value_of("root"));
            asked.borrow_mut().push((file.clone(), root.clone()));
            serde_json::json!({"program": file, "cwd": root})
        });
        let debugger = DeclaredDebugger {
            owner: "cards".into(),
            owner_name: "Cards".into(),
            id: "card-debug".into(),
            languages: vec!["card".into()],
            program: fake_debug_adapter().to_string_lossy().into_owned(),
            args: args.iter().map(ToString::to_string).collect(),
            configurations: vec![DeclaredDebugConfiguration {
                name: "Debug card".into(),
                start: DebugStart::Launch,
                arguments,
            }],
            launch: DebugLaunchFields::default(),
        };
        cx.update(|_, cx| {
            let registry = cx.default_global::<DebuggerRegistry>();
            registry.unregister_owner("cards");
            registry.register(debugger);
        });
    };
    cx.update(|_, cx| {
        let kinds = cx.default_global::<ProjectKindRegistry>();
        kinds
            .register("cards", "deck", |name| name == "cards.toml")
            .unwrap();
        let languages = cx.default_global::<LanguageIdRegistry>();
        languages.register("cards", "card", |name| name.ends_with(".card").then_some(5));
        cx.default_global::<BreakpointLanguages>()
            .register("cards", "card");
    });
    declare(&[], cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap();
        workspace.open_file(&notes, window, cx);
    });
    expect_project_roots(&workspace, &[("app", "cards/deck")], cx);

    let said = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, cx| {
            let center = NotificationCenter::global(cx).read(cx);
            let texts = center.shown().map(|(_, shown)| shown.text.to_string());
            texts.last()
        })
    };
    let start = |cx: &mut gpui::VisualTestContext| {
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.start_debugging(window, cx)
        });
    };
    let sessions = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, _| workspace.debug_sessions())
    };
    let status = |cx: &mut gpui::VisualTestContext| {
        let status = workspace.read_with(cx, |workspace, _| workspace.debug_status());
        status.map(|status| status.to_string())
    };
    // Waits for the adapter, a real process, until the sessions are as `wanted` says.
    let wait = |wanted: &dyn Fn(&[RunningDebugSession]) -> bool,
                cx: &mut gpui::VisualTestContext| {
        let start = std::time::Instant::now();
        loop {
            cx.run_until_parked();
            let sessions = sessions(cx);
            if wanted(&sessions) {
                return sessions;
            }
            let waited = start.elapsed() < std::time::Duration::from_secs(20);
            assert!(waited, "the sessions are {sessions:?}");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    };
    let running = |sessions: &[RunningDebugSession]| matches!(sessions, [session] if session.state == DebugSessionState::Running);
    let none = |sessions: &[RunningDebugSession]| sessions.is_empty();

    // No debugger for the file of the active tab: the user is told, and nothing starts.
    start(cx);
    let refusal = "No installed debugger can be started on this kind of file.";
    assert_eq!(said(cx).as_deref(), Some(refusal));
    assert!(sessions(cx).is_empty() && status(cx).is_none());

    // One that is only for run configurations is not started on a file.
    let compiled = DeclaredDebugger {
        owner: "compiled".into(),
        owner_name: "Compiled".into(),
        id: "compiled-debug".into(),
        languages: vec!["compiled".into()],
        program: fake_debug_adapter().to_string_lossy().into_owned(),
        args: Vec::new(),
        configurations: Vec::new(),
        launch: DebugLaunchFields::default(),
    };
    cx.update(|_, cx| {
        let languages = cx.default_global::<LanguageIdRegistry>();
        languages.register("compiled", "compiled", |name| {
            (name == "notes.txt").then_some(9)
        });
        cx.default_global::<DebuggerRegistry>().register(compiled);
    });
    start(cx);
    let refusal = "A compiled file is not debugged by itself, and nothing to run was found.";
    assert_eq!(said(cx).as_deref(), Some(refusal));
    assert!(sessions(cx).is_empty());
    cx.update(|_, cx| {
        cx.default_global::<DebuggerRegistry>()
            .unregister_owner("compiled");
    });

    // A breakpoint counts until something is debugged; then, only once confirmed.
    let breakpoint = workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_file(&card, window, cx);
        workspace.set_breakpoint(&card, Breakpoint::at(0), cx)
    });
    let shown = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, _| workspace.breakpoints().shown(breakpoint))
    };
    assert_eq!(shown(cx), Some(BreakpointShown::Verified));
    start(cx);
    let [session] = &sessions(cx)[..] else {
        panic!("not one session");
    };
    assert_eq!(
        (&*session.owner, &*session.debugger),
        ("cards", "card-debug")
    );
    assert_eq!(session.state, DebugSessionState::Starting);
    assert_eq!(status(cx).as_deref(), Some("Starting debugger: Debug card"));
    assert_eq!(shown(cx), Some(BreakpointShown::Unverified));
    // It was started on the file, in the root of the file's project, both named as the
    // folder really is.
    let real = folder.0.canonicalize().unwrap();
    let text = |inside: &str| real.join(inside).to_string_lossy().into_owned();
    assert_eq!(*asked.borrow(), [(text("app/a.card"), text("app"))]);

    // The adapter is greeted, configured and launches the program.
    wait(&running, cx);
    assert_eq!(status(cx).as_deref(), Some("Debugging: Debug card"));
    // What is being debugged is not started again.
    start(cx);
    let refusal = "Debug card is being debugged already: stop it first.";
    assert_eq!(said(cx).as_deref(), Some(refusal));
    assert_eq!(sessions(cx).len(), 1);

    // Stopped, the session is over when the adapter has ended, and nothing is wrong.
    workspace.update(cx, |workspace, _| workspace.stop_debugging());
    wait(&none, cx);
    assert_eq!(shown(cx), Some(BreakpointShown::Verified));
    assert!(status(cx).is_none());
    assert_eq!(said(cx).as_deref(), Some(refusal));

    // An adapter that dies ends its session too, and the user is told how it ended.
    declare(&["--crash"], cx);
    start(cx);
    assert_eq!(sessions(cx)[0].id, xm_project::DebugSessionId(2));
    wait(&none, cx);
    assert_eq!(shown(cx), Some(BreakpointShown::Verified));
    // Why is in what it printed, which the user is pointed to.
    let died = "The debugger card-debug exited with code 3. \
                \u{201c}Debug: Debug card\u{201d} in the Output panel has what it printed.";
    assert_eq!(said(cx).as_deref(), Some(died));

    // One that cannot be started is said at once.
    cx.update(|_, cx| {
        let registry = cx.default_global::<DebuggerRegistry>();
        let mut missing = registry.debuggers()[0].clone();
        missing.program = "/nowhere/xm-missing-adapter".into();
        registry.unregister_owner("cards");
        registry.register(missing);
    });
    start(cx);
    assert!(sessions(cx).is_empty());
    let missing = said(cx).unwrap();
    assert!(
        missing.starts_with("The debugger card-debug was not started: "),
        "{missing}"
    );

    // Closing the window ends what is being debugged from it.
    declare(&[], cx);
    start(cx);
    wait(&running, cx);
    cx.update(|window, cx| {
        workspace.update(cx, |workspace, cx| {
            assert!(workspace.window_should_close(window, cx));
        })
    });
    assert!(sessions(cx).is_empty());
    assert_eq!(shown(cx), Some(BreakpointShown::Verified));
}

#[gpui::test]
fn a_debug_session_is_sent_the_breakpoints_and_what_it_answers_is_shown(cx: &mut TestAppContext) {
    use serde_json::{Value, json};
    use xm_editor::MarkerIcon;
    use xm_project::{Breakpoint, BreakpointShown, BreakpointState, DebugSessionId};

    let folder = TestFolder::new("debug-breakpoints", &["a.card", "b.card", "c.txt"]);
    let real = folder.0.canonicalize().unwrap();
    let (a, b, c) = (real.join("a.card"), real.join("b.card"), real.join("c.txt"));
    let (d, record) = (real.join("d.card"), real.join("record"));
    std::fs::write(&a, "one\ntwo\nthree\nfour\nfive\nsix\n").unwrap();
    let (workspace, cx) = open_workspace(cx);
    cx.update(|_, cx| {
        let languages = cx.default_global::<LanguageIdRegistry>();
        languages.register("cards", "card", |name| name.ends_with(".card").then_some(5));
        languages.register("cards", "text", |name| name.ends_with(".txt").then_some(4));
        let allowed = cx.default_global::<BreakpointLanguages>();
        allowed.register("cards", "card");
        allowed.register("cards", "text");
        let debugger = DeclaredDebugger {
            owner: "cards".into(),
            owner_name: "Cards".into(),
            id: "card-debug".into(),
            languages: vec!["card".into()],
            program: fake_debug_adapter().to_string_lossy().into_owned(),
            args: vec![format!("--record={}", record.display())],
            configurations: vec![DeclaredDebugConfiguration {
                name: "Debug card".into(),
                start: DebugStart::Launch,
                arguments: std::rc::Rc::new(|_| Value::Null),
            }],
            launch: DebugLaunchFields::default(),
        };
        cx.default_global::<DebuggerRegistry>().register(debugger);
    });
    let conditional = |line: usize, condition: &str| Breakpoint {
        condition: Some(condition.into()),
        ..Breakpoint::at(line)
    };
    // Before anything is debugged: in two files of the debugger's language, one of them
    // not open, and in a file of another.
    let (plain, never, next) = workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&real, window, cx).unwrap();
        workspace.open_file(&a, window, cx);
        let plain = workspace.set_breakpoint(&a, Breakpoint::at(1), cx);
        let never = workspace.set_breakpoint(&a, conditional(3, "never"), cx);
        let off = Breakpoint {
            enabled: false,
            ..Breakpoint::at(4)
        };
        workspace.set_breakpoint(&a, off, cx);
        let next = workspace.set_breakpoint(&b, conditional(0, "next"), cx);
        workspace.set_breakpoint(&c, Breakpoint::at(0), cx);
        (plain, never, next)
    });
    // What the adapter was sent so far: the file and its breakpoints, request by request.
    let sent = || {
        let record = std::fs::read_to_string(&record).unwrap_or_default();
        let request = |line: &str| {
            let arguments: Value = serde_json::from_str(line).unwrap();
            let path = arguments["source"]["path"].as_str().unwrap().to_string();
            (path, arguments["breakpoints"].clone())
        };
        record.lines().map(request).collect::<Vec<_>>()
    };
    let text = |path: &std::path::Path| path.to_string_lossy().into_owned();
    let session = DebugSessionId(1);
    let shown = |id, cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, _| workspace.breakpoints().shown(id))
    };
    let state = |id, cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, _| {
            workspace.breakpoints().state(session, id)
        })
    };
    // Waits for the adapter, a real process, until `done`.
    let wait = |done: &dyn Fn(&mut gpui::VisualTestContext) -> bool,
                cx: &mut gpui::VisualTestContext| {
        let start = std::time::Instant::now();
        while !done(cx) {
            let waited = start.elapsed() < std::time::Duration::from_secs(20);
            assert!(waited, "the adapter was sent {:?}", sent());
            std::thread::sleep(std::time::Duration::from_millis(20));
            cx.run_until_parked();
        }
    };
    let icons = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, cx| {
            let document = workspace.document_of(&a, cx).unwrap();
            let markers = document.read(cx).gutter_markers(BREAKPOINT_MARKERS);
            let icon = |marker: &xm_editor::GutterMarker| (marker.line, marker.look.icon.clone());
            markers.iter().map(icon).collect::<Vec<_>>()
        })
    };
    let glyph = |glyph: &str| MarkerIcon::Glyph(glyph.to_string().into());

    // Started, the session is sent those of its language, file by file, the enabled ones,
    // with lines counted from 1; and each is as the adapter says.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.start_debugging(window, cx)
    });
    assert_eq!(shown(plain, cx), Some(BreakpointShown::Unverified));
    wait(&|cx| state(next, cx) != BreakpointState::Unverified, cx);
    let first = [
        (
            text(&a),
            json!([{"line": 2}, {"line": 4, "condition": "never"}]),
        ),
        (text(&b), json!([{"line": 1, "condition": "next"}])),
    ];
    assert_eq!(sent(), first);
    assert_eq!(state(plain, cx), BreakpointState::Verified { line: 1 });
    assert_eq!(state(never, cx), BreakpointState::Unverified);
    assert_eq!(state(next, cx), BreakpointState::Verified { line: 1 });
    assert_eq!(shown(never, cx), Some(BreakpointShown::Unverified));
    let drawn = [(1, MarkerIcon::Dot), (3, glyph("◎")), (4, MarkerIcon::Dot)];
    assert_eq!(icons(cx), drawn);

    // One more: hollow until the adapter, sent the file's again, takes it.
    let added = workspace.update(cx, |workspace, cx| {
        let log = Breakpoint {
            hit_count: Some("3".into()),
            log_message: Some("here".into()),
            ..Breakpoint::at(5)
        };
        workspace.set_breakpoint(&a, log, cx)
    });
    assert_eq!(icons(cx)[3], (5, glyph("◇")));
    wait(
        &|cx| shown(added, cx) == Some(BreakpointShown::Verified),
        cx,
    );
    assert_eq!(icons(cx)[3], (5, glyph("◆")));
    let with_added = json!([{"line": 2}, {"line": 4, "condition": "never"},
        {"line": 6, "hitCondition": "3", "logMessage": "here"}]);
    assert_eq!(sent()[2..], [(text(&a), with_added)]);

    // Removed, enabled, moved by an edit: the file's are sent each time.
    workspace.update(cx, |workspace, cx| {
        workspace.remove_breakpoint(never, cx);
        workspace.enable_all_breakpoints(true, cx);
        let document = workspace.document_of(&a, cx).unwrap();
        document.update(cx, |document, cx| document.replace(&[(0..0, "zero\n")], cx));
    });
    wait(&|_| sent().len() == 6, cx);
    let log = json!({"line": 7, "hitCondition": "3", "logMessage": "here"});
    let moved = json!([{"line": 3}, {"line": 6}, log]);
    assert_eq!(sent()[5], (text(&a), moved));
    // A file that is not of the session's language was never sent, though enabled again.
    assert!(sent().iter().all(|(path, _)| *path != text(&c)));

    // Renamed, the file has none for the adapter, and the new one has them.
    std::fs::rename(&b, &d).unwrap();
    workspace.update(cx, |workspace, cx| workspace.move_open_files(&b, &d, cx));
    wait(&|_| sent().len() == 8, cx);
    let renamed = [
        (text(&b), json!([])),
        (text(&d), json!([{"line": 1, "condition": "next"}])),
    ];
    assert_eq!(sent()[6..], renamed);

    // Over, nothing says they will not hold; and nothing more is sent.
    workspace.update(cx, |workspace, _| workspace.stop_debugging());
    wait(
        &|cx| workspace.read_with(cx, |workspace, _| workspace.debug_sessions().is_empty()),
        cx,
    );
    assert_eq!(state(plain, cx), BreakpointState::Unverified);
    assert_eq!(shown(plain, cx), Some(BreakpointShown::Verified));
    workspace.update(cx, |workspace, cx| workspace.remove_all_breakpoints(cx));
    assert_eq!(sent().len(), 8);
}

#[gpui::test]
fn a_debug_session_is_sent_the_breakpoints_of_the_files_inside_its_folder_only(
    cx: &mut TestAppContext,
) {
    use xm_project::{Breakpoint, BreakpointShown, BreakpointState, DebugSessionId};

    let files = [
        "app/cards.toml",
        "app/a.card",
        "app/inner/cards.toml",
        "app/inner/d.card",
        "lib/cards.toml",
        "lib/b.card",
        "c.card",
    ];
    let folder = TestFolder::new("debug-breakpoints-by-root", &files);
    let real = folder.0.canonicalize().unwrap();
    let [a, d, b, c] =
        ["app/a.card", "app/inner/d.card", "lib/b.card", "c.card"].map(|file| real.join(file));
    // What the adapters are sent about breakpoints, a line each. Not in the project.
    let record = TestFolder::new("debug-breakpoints-by-root-record", &["record"]);
    let record = record.0.join("record");
    let (workspace, cx) = open_workspace(cx);
    cx.update(|_, cx| {
        let kinds = cx.default_global::<ProjectKindRegistry>();
        kinds
            .register("cards", "deck", |name| name == "cards.toml")
            .unwrap();
        let languages = cx.default_global::<LanguageIdRegistry>();
        languages.register("cards", "card", |name| name.ends_with(".card").then_some(5));
        cx.default_global::<BreakpointLanguages>()
            .register("cards", "card");
        let debugger = DeclaredDebugger {
            owner: "cards".into(),
            owner_name: "Cards".into(),
            id: "card-debug".into(),
            languages: vec!["card".into()],
            program: fake_debug_adapter().to_string_lossy().into_owned(),
            args: vec![format!("--record={}", record.display())],
            configurations: vec![DeclaredDebugConfiguration {
                name: "Debug card".into(),
                start: DebugStart::Launch,
                arguments: std::rc::Rc::new(|_| serde_json::Value::Null),
            }],
            launch: DebugLaunchFields::default(),
        };
        cx.default_global::<DebuggerRegistry>().register(debugger);
    });
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&real, window, cx).unwrap();
    });
    let roots = ["app", "app/inner", "lib"].map(|root| (root, "cards/deck"));
    expect_project_roots(&workspace, &roots, cx);
    let set = |file: &std::path::Path, line: usize, cx: &mut gpui::VisualTestContext| {
        workspace.update(cx, |workspace, cx| {
            workspace.set_breakpoint(file, Breakpoint::at(line), cx)
        })
    };
    let start_on = |file: &std::path::Path, cx: &mut gpui::VisualTestContext| {
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_file(file, window, cx);
            workspace.start_debugging(window, cx);
        });
    };
    let shown = |id, cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, _| {
            workspace.breakpoints().shown(id).unwrap()
        })
    };
    // Whether the session `session` has confirmed the breakpoint `id`.
    let took = |session: u64, id, cx: &mut gpui::VisualTestContext| {
        let session = DebugSessionId(session);
        let state = workspace.read_with(cx, |workspace, _| {
            workspace.breakpoints().state(session, id)
        });
        matches!(state, BreakpointState::Verified { .. })
    };
    // Waits for the adapters, real processes, until `done`.
    let wait = |done: &dyn Fn(&mut gpui::VisualTestContext) -> bool,
                cx: &mut gpui::VisualTestContext| {
        let start = std::time::Instant::now();
        while !done(cx) {
            assert!(start.elapsed() < std::time::Duration::from_secs(20));
            std::thread::sleep(std::time::Duration::from_millis(20));
            cx.run_until_parked();
        }
    };
    // The files the adapters were sent the breakpoints of so far, in order.
    let sent = || {
        let lines = std::fs::read_to_string(&record).unwrap_or_default();
        let file = |line: &str| {
            let sent: serde_json::Value = serde_json::from_str(line).unwrap();
            let path = std::path::Path::new(sent["source"]["path"].as_str().unwrap());
            path.strip_prefix(&real)
                .unwrap()
                .to_str()
                .unwrap()
                .to_string()
        };
        lines.lines().map(file).collect::<Vec<_>>()
    };
    let all = [&a, &d, &b, &c].map(|file| set(file, 0, cx));
    let [in_a, in_d, in_b, in_c] = all;
    let (verified, unverified) = (BreakpointShown::Verified, BreakpointShown::Unverified);

    // A session in a root: the breakpoints of the files inside it wait for it and are sent
    // to it, those in a root nested in it included; no others.
    start_on(&a, cx);
    assert_eq!(
        all.map(|id| shown(id, cx)),
        [unverified, unverified, verified, verified]
    );
    wait(&|cx| took(1, in_a, cx) && took(1, in_d, cx), cx);
    assert_eq!(sent(), ["app/a.card", "app/inner/d.card"]);
    assert!(!took(1, in_b, cx) && !took(1, in_c, cx));
    assert_eq!(all.map(|id| shown(id, cx)), [verified; 4]);

    // One in the nested root, at the same time: not those of the root around it.
    start_on(&d, cx);
    wait(&|cx| took(2, in_d, cx), cx);
    assert_eq!(sent()[2..], ["app/inner/d.card"]);
    assert!(![in_a, in_b, in_c].iter().any(|id| took(2, *id, cx)));

    // A change is sent to every session that stops in the file, and waits for one of them.
    let more_d = set(&d, 1, cx);
    assert_eq!(shown(more_d, cx), unverified);
    wait(&|cx| took(1, more_d, cx) && took(2, more_d, cx), cx);
    assert_eq!(shown(more_d, cx), verified);
    assert_eq!(sent()[3..], ["app/inner/d.card"; 2]);
    let more_a = set(&a, 1, cx);
    let more_b = set(&b, 1, cx);
    assert_eq!(
        (shown(more_a, cx), shown(more_b, cx)),
        (unverified, verified)
    );
    wait(&|cx| took(1, more_a, cx), cx);
    assert!(!took(2, more_a, cx) && !took(1, more_b, cx) && !took(2, more_b, cx));
    assert_eq!(sent()[5..], ["app/a.card"]);

    // One started outside every root runs in the open folder: every file in it is its.
    start_on(&c, cx);
    wait(&|cx| all.iter().all(|id| took(3, *id, cx)), cx);
    let every = ["app/a.card", "app/inner/d.card", "c.card", "lib/b.card"];
    assert_eq!(sent()[6..], every);

    workspace.update(cx, |workspace, _| {
        for session in 1..=3 {
            workspace.stop_debug_session(DebugSessionId(session));
        }
    });
    wait(
        &|cx| workspace.read_with(cx, |workspace, _| workspace.debug_sessions().is_empty()),
        cx,
    );
}

#[gpui::test]
fn a_debug_session_follows_what_its_adapter_says_of_a_breakpoint_later(cx: &mut TestAppContext) {
    use xm_project::{Breakpoint, BreakpointState, DebugSessionId};

    let folder = TestFolder::new("debug-breakpoint-events", &["a.card"]);
    let a = folder.0.canonicalize().unwrap().join("a.card");
    std::fs::write(&a, "one\ntwo\nthree\nfour\nfive\nsix\n").unwrap();
    let (workspace, cx) = open_workspace(cx);
    cx.update(|_, cx| {
        let languages = cx.default_global::<LanguageIdRegistry>();
        languages.register("cards", "card", |name| name.ends_with(".card").then_some(5));
        cx.default_global::<BreakpointLanguages>()
            .register("cards", "card");
        let debugger = DeclaredDebugger {
            owner: "cards".into(),
            owner_name: "Cards".into(),
            id: "card-debug".into(),
            languages: vec!["card".into()],
            program: fake_debug_adapter().to_string_lossy().into_owned(),
            args: Vec::new(),
            configurations: vec![DeclaredDebugConfiguration {
                name: "Debug card".into(),
                start: DebugStart::Launch,
                arguments: std::rc::Rc::new(|_| serde_json::Value::Null),
            }],
            launch: DebugLaunchFields::default(),
        };
        cx.default_global::<DebuggerRegistry>().register(debugger);
    });
    // By its condition the fake adapter changes its mind about each once it has answered.
    let [stale, lost, gone, later] = workspace.update_in(cx, |workspace, window, cx| {
        workspace
            .open_folder(folder.0.canonicalize().unwrap(), window, cx)
            .unwrap();
        workspace.open_file(&a, window, cx);
        let mut line = 0;
        ["stale", "lost", "gone", "later"].map(|condition| {
            let breakpoint = Breakpoint {
                condition: Some(condition.into()),
                ..Breakpoint::at(line)
            };
            line += 1;
            workspace.set_breakpoint(&a, breakpoint, cx)
        })
    });
    let state = |id, cx: &mut gpui::VisualTestContext| {
        let session = DebugSessionId(1);
        workspace.read_with(cx, |workspace, _| {
            workspace.breakpoints().state(session, id)
        })
    };
    // Waits for the adapter, a real process, until `done`.
    let wait = |done: &dyn Fn(&mut gpui::VisualTestContext) -> bool,
                cx: &mut gpui::VisualTestContext| {
        let start = std::time::Instant::now();
        while !done(cx) {
            assert!(start.elapsed() < std::time::Duration::from_secs(20));
            std::thread::sleep(std::time::Duration::from_millis(20));
            cx.run_until_parked();
        }
    };
    let unverified = BreakpointState::Unverified;
    // Where the one confirmed later is said to be: on the line after its own.
    let moved = BreakpointState::Verified { line: 4 };

    // The last thing the adapter says is that it took the one it had not taken.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.start_debugging(window, cx)
    });
    wait(&|cx| state(later, cx) == moved, cx);
    // Before that: one it had taken is not any more, and one it removed is not either.
    assert_eq!(state(lost, cx), unverified);
    assert_eq!(state(gone, cx), unverified);
    assert_eq!(state(stale, cx), unverified);

    // Sent again, the breakpoints have other ids: what the adapter then says by an id of
    // before, here that it took the first, is of nothing.
    let added = workspace.update(cx, |workspace, cx| {
        workspace.set_breakpoint(&a, Breakpoint::at(5), cx)
    });
    let answered = BreakpointState::Verified { line: 5 };
    wait(
        &|cx| state(added, cx) == answered && state(later, cx) == moved,
        cx,
    );
    assert_eq!(state(stale, cx), unverified);
    assert_eq!(state(lost, cx), unverified);

    // With the session, what it knew is gone.
    workspace.update(cx, |workspace, _| workspace.stop_debugging());
    wait(
        &|cx| workspace.read_with(cx, |workspace, _| workspace.debug_sessions().is_empty()),
        cx,
    );
    assert_eq!(state(later, cx), unverified);
}

#[gpui::test]
fn a_breakpoint_is_shown_on_the_line_a_debug_session_took_it_on(cx: &mut TestAppContext) {
    use xm_project::{Breakpoint, BreakpointState, DebugSessionId};

    let folder = TestFolder::new("debug-breakpoint-line", &["a.card"]);
    let real = folder.0.canonicalize().unwrap();
    let a = real.join("a.card");
    std::fs::write(&a, "one\ntwo\nthree\nfour\nfive\n").unwrap();
    let (workspace, cx) = open_workspace(cx);
    cx.update(|_, cx| {
        let languages = cx.default_global::<LanguageIdRegistry>();
        languages.register("cards", "card", |name| name.ends_with(".card").then_some(5));
        cx.default_global::<BreakpointLanguages>()
            .register("cards", "card");
        let debugger = DeclaredDebugger {
            owner: "cards".into(),
            owner_name: "Cards".into(),
            id: "card-debug".into(),
            languages: vec!["card".into()],
            program: fake_debug_adapter().to_string_lossy().into_owned(),
            args: Vec::new(),
            configurations: vec![DeclaredDebugConfiguration {
                name: "Debug card".into(),
                start: DebugStart::Launch,
                arguments: std::rc::Rc::new(|_| serde_json::Value::Null),
            }],
            launch: DebugLaunchFields::default(),
        };
        cx.default_global::<DebuggerRegistry>().register(debugger);
    });
    // The fake adapter takes a breakpoint with this condition on the line after.
    let next = |line: usize| Breakpoint {
        condition: Some("next".into()),
        ..Breakpoint::at(line)
    };
    let moved = workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&real, window, cx).unwrap();
        workspace.open_file(&a, window, cx);
        workspace.select_panel(&DebugPanel::ID.into(), cx);
        workspace.set_breakpoint(&a, Breakpoint::at(0), cx);
        workspace.set_breakpoint(&a, next(2), cx)
    });
    cx.run_until_parked();
    let panel = workspace.read_with(cx, |workspace, _| {
        let view = workspace.panel_view(DebugPanel::ID).unwrap().clone();
        view.downcast::<DebugPanel>().unwrap()
    });
    // The lines the breakpoints are on: their own, in the gutter, and in the view.
    let lines = |cx: &mut gpui::VisualTestContext| {
        let rows = panel.read_with(cx, |panel, cx| panel.rows(cx));
        let listed: Vec<usize> = rows.iter().map(|row| row.line).collect();
        workspace.read_with(cx, |workspace, cx| {
            let own = workspace.breakpoints().in_file(&a).iter();
            let own: Vec<usize> = own.map(|(_, breakpoint)| breakpoint.line).collect();
            let document = workspace.document_of(&a, cx).unwrap();
            let markers = document.read(cx).gutter_markers(BREAKPOINT_MARKERS);
            let drawn: Vec<usize> = markers.iter().map(|marker| marker.line).collect();
            (own, drawn, listed)
        })
    };
    let state = |id, cx: &mut gpui::VisualTestContext| {
        let session = DebugSessionId(1);
        workspace.read_with(cx, |workspace, _| {
            workspace.breakpoints().state(session, id)
        })
    };
    // Waits for the adapter, a real process, until `done`.
    let wait = |done: &dyn Fn(&mut gpui::VisualTestContext) -> bool,
                cx: &mut gpui::VisualTestContext| {
        let start = std::time::Instant::now();
        while !done(cx) {
            assert!(start.elapsed() < std::time::Duration::from_secs(20));
            std::thread::sleep(std::time::Duration::from_millis(20));
            cx.run_until_parked();
        }
    };
    let ended = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, _| workspace.debug_sessions().is_empty())
    };
    assert_eq!(lines(cx), (vec![0, 2], vec![0, 2], vec![0, 2]));

    // Taken on the line after, it is shown there, and stays where it was set.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.start_debugging(window, cx)
    });
    wait(
        &|cx| state(moved, cx) == BreakpointState::Verified { line: 3 },
        cx,
    );
    assert_eq!(lines(cx), (vec![0, 2], vec![0, 3], vec![0, 3]));

    // A line typed above: both lines go down, and so does where the session has it.
    workspace.update(cx, |workspace, cx| {
        let document = workspace.document_of(&a, cx).unwrap();
        document.update(cx, |document, cx| document.replace(&[(4..4, "half\n")], cx));
    });
    assert_eq!(lines(cx), (vec![0, 3], vec![0, 4], vec![0, 4]));
    wait(
        &|cx| state(moved, cx) == BreakpointState::Verified { line: 4 },
        cx,
    );
    assert_eq!(lines(cx), (vec![0, 3], vec![0, 4], vec![0, 4]));

    // The session over, it is shown on its own line again.
    workspace.update(cx, |workspace, _| workspace.stop_debugging());
    wait(&ended, cx);
    assert_eq!(lines(cx), (vec![0, 3], vec![0, 3], vec![0, 3]));

    // A click where it is shown takes it away; then its own line can have another.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.start_debugging(window, cx)
    });
    let shown_line = |id, cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, _| workspace.breakpoints().shown_line(id))
    };
    wait(&|cx| shown_line(moved, cx) == Some(4), cx);
    workspace.update(cx, |workspace, cx| {
        workspace.toggle_breakpoint(&a, 4, cx);
        assert!(workspace.breakpoints().get(moved).is_none());
        workspace.toggle_breakpoint(&a, 3, cx);
    });
    assert_eq!(lines(cx).0, [0, 3]);
    workspace.update(cx, |workspace, _| workspace.stop_debugging());
    wait(&ended, cx);
}

#[gpui::test]
fn breakpoint_options_the_adapter_cannot_honour_are_shown_and_not_sent(cx: &mut TestAppContext) {
    use serde_json::{Value, json};
    use xm_editor::MarkerIcon;
    use xm_project::{Breakpoint, BreakpointShown};

    let folder = TestFolder::new("debug-breakpoint-options", &["a.card"]);
    let real = folder.0.canonicalize().unwrap();
    let (a, record) = (real.join("a.card"), real.join("record"));
    std::fs::write(&a, "one\ntwo\nthree\nfour\n").unwrap();
    let (workspace, cx) = open_workspace(cx);
    cx.update(|_, cx| {
        let languages = cx.default_global::<LanguageIdRegistry>();
        languages.register("cards", "card", |name| name.ends_with(".card").then_some(5));
        cx.default_global::<BreakpointLanguages>()
            .register("cards", "card");
        let debugger = DeclaredDebugger {
            owner: "cards".into(),
            owner_name: "Cards".into(),
            id: "card-debug".into(),
            languages: vec!["card".into()],
            program: fake_debug_adapter().to_string_lossy().into_owned(),
            // An adapter that says it can do nothing with a breakpoint but stop at it.
            args: vec!["--plain".into(), format!("--record={}", record.display())],
            configurations: vec![DeclaredDebugConfiguration {
                name: "Debug card".into(),
                start: DebugStart::Launch,
                arguments: std::rc::Rc::new(|_| Value::Null),
            }],
            launch: DebugLaunchFields::default(),
        };
        cx.default_global::<DebuggerRegistry>().register(debugger);
    });
    // The fake adapter would refuse the first, if it were sent its condition.
    let conditional = workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&real, window, cx).unwrap();
        workspace.open_file(&a, window, cx);
        workspace.select_panel(&DebugPanel::ID.into(), cx);
        let conditional = Breakpoint {
            condition: Some("never".into()),
            ..Breakpoint::at(0)
        };
        let log = Breakpoint {
            hit_count: Some("2".into()),
            log_message: Some("here".into()),
            ..Breakpoint::at(1)
        };
        workspace.set_breakpoint(&a, log, cx);
        workspace.set_breakpoint(&a, Breakpoint::at(2), cx);
        workspace.set_breakpoint(&a, conditional, cx)
    });
    cx.run_until_parked();
    let panel = workspace.read_with(cx, |workspace, _| {
        let view = workspace.panel_view(DebugPanel::ID).unwrap().clone();
        view.downcast::<DebugPanel>().unwrap()
    });
    // By line: the mark in the gutter with what it says, and what the view says.
    let shown = |cx: &mut gpui::VisualTestContext| {
        let rows = panel.read_with(cx, |panel, cx| panel.rows(cx));
        workspace.read_with(cx, |workspace, cx| {
            let document = workspace.document_of(&a, cx).unwrap();
            let mut markers = document
                .read(cx)
                .gutter_markers(BREAKPOINT_MARKERS)
                .to_vec();
            markers.sort_by_key(|marker| marker.line);
            let shown = markers.into_iter().zip(rows).map(|(marker, row)| {
                let tooltip = marker.look.tooltip.unwrap_or_default().to_string();
                assert_eq!((marker.line, &tooltip), (row.line, &row.says));
                (marker.look.icon, tooltip)
            });
            shown.collect::<Vec<_>>()
        })
    };
    let glyph = |glyph: &str| MarkerIcon::Glyph(glyph.to_string().into());
    let text = |text: &str| text.to_string();
    let field = |cx: &mut gpui::VisualTestContext| {
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.edit_breakpoint_option(BreakpointOption::Condition, window, cx);
            workspace.breakpoint_field_label(cx).unwrap()
        })
    };
    let idle = [
        (glyph("◉"), text("Condition: never")),
        (glyph("◆"), text("Hit count: 2 · Log message: here")),
        (MarkerIcon::Dot, text("")),
    ];
    assert_eq!(shown(cx), idle);
    assert_eq!(field(cx), "Condition");

    // The adapter is sent only where to stop, and so takes all three.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.start_debugging(window, cx)
    });
    let start = std::time::Instant::now();
    let verified = Some(BreakpointShown::Verified);
    while workspace.read_with(cx, |workspace, _| {
        workspace.breakpoints().shown(conditional)
    }) != verified
    {
        assert!(start.elapsed() < std::time::Duration::from_secs(20));
        std::thread::sleep(std::time::Duration::from_millis(20));
        cx.run_until_parked();
    }
    let sent = std::fs::read_to_string(&record).unwrap();
    let sent: Value = serde_json::from_str(sent.lines().next().unwrap()).unwrap();
    assert_eq!(
        sent["breakpoints"],
        json!([{"line": 2}, {"line": 3}, {"line": 1}])
    );
    // What it cannot honour is said, in the gutter, in the view and in the field.
    let no = "(not supported by what is being debugged)";
    let debugging = [
        (glyph("⊘"), format!("Condition: never {no}")),
        (
            glyph("⊘"),
            format!("Hit count: 2 {no} · Log message: here {no}"),
        ),
        (MarkerIcon::Dot, text("")),
    ];
    assert_eq!(shown(cx), debugging);
    assert_eq!(field(cx), format!("Condition {no}"));

    // The session over, nothing says they will not be honoured.
    workspace.update(cx, |workspace, _| workspace.stop_debugging());
    while !workspace.read_with(cx, |workspace, _| workspace.debug_sessions().is_empty()) {
        assert!(start.elapsed() < std::time::Duration::from_secs(40));
        std::thread::sleep(std::time::Duration::from_millis(20));
        cx.run_until_parked();
    }
    assert_eq!(shown(cx), idle);
    assert_eq!(field(cx), "Condition");
}

#[gpui::test]
fn start_debugging_asks_once_what_to_debug_a_project_with(cx: &mut TestAppContext) {
    let folder = TestFolder::new("debug-choice", &["a.card"]);
    let sessions = TestFolder::new("debug-choice-store", &[]);
    let real = folder.0.canonicalize().unwrap();
    let a = real.join("a.card");
    let (workspace, cx) = open_workspace(cx);
    cx.update(|_, cx| {
        cx.set_global(SessionStore(sessions.0.clone()));
        let languages = cx.default_global::<LanguageIdRegistry>();
        languages.register("cards", "card", |name| name.ends_with(".card").then_some(5));
        let configuration = |name: &'static str| DeclaredDebugConfiguration {
            name: name.into(),
            start: DebugStart::Launch,
            arguments: std::rc::Rc::new(|_| serde_json::Value::Null),
        };
        let debugger = |id: &'static str, configurations: &[&'static str]| DeclaredDebugger {
            owner: "cards".into(),
            owner_name: "Cards".into(),
            id: id.into(),
            languages: vec!["card".into()],
            program: fake_debug_adapter().to_string_lossy().into_owned(),
            args: Vec::new(),
            configurations: configurations.iter().copied().map(configuration).collect(),
            launch: DebugLaunchFields::default(),
        };
        let registry = cx.default_global::<DebuggerRegistry>();
        registry.register(debugger("card-debug", &["Run", "Attach"]));
        registry.register(debugger("deck-debug", &["Deal"]));
    });
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&real, window, cx).unwrap();
        workspace.open_file(&a, window, cx);
    });
    cx.run_until_parked();
    // What the list offers, if it is shown.
    let offered = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, cx| {
            let (picker, _) = workspace.command_palette.as_ref()?;
            let rows = picker.read(cx).rows();
            Some(rows.map(ToString::to_string).collect::<Vec<_>>())
        })
    };
    // What is being debugged: the debugger and the configuration.
    let debugged = |cx: &mut gpui::VisualTestContext| {
        let sessions = workspace.read_with(cx, |workspace, _| workspace.debug_sessions());
        let named = |session: &RunningDebugSession| {
            format!("{}: {}", session.debugger, session.configuration)
        };
        sessions.iter().map(named).collect::<Vec<_>>()
    };
    let stop = |cx: &mut gpui::VisualTestContext| {
        workspace.update(cx, |workspace, _| workspace.stop_debugging());
        let start = std::time::Instant::now();
        while !debugged(cx).is_empty() {
            assert!(start.elapsed() < std::time::Duration::from_secs(20));
            std::thread::sleep(std::time::Duration::from_millis(20));
            cx.run_until_parked();
        }
    };
    let start = |cx: &mut gpui::VisualTestContext| {
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.start_debugging(window, cx)
        });
    };
    let all = ["card-debug: Run", "card-debug: Attach", "deck-debug: Deal"];

    // Several to start: the user is asked, and may leave it.
    start(cx);
    assert_eq!(offered(cx).unwrap(), all);
    assert_eq!(debugged(cx), [""; 0]);
    cx.simulate_keystrokes("escape");
    assert_eq!((offered(cx), debugged(cx)), (None, vec![]));

    // The one chosen is started, and is what the project is debugged with from now on.
    start(cx);
    cx.simulate_keystrokes("down enter");
    assert_eq!(
        (offered(cx), debugged(cx)),
        (None, vec!["card-debug: Attach".to_string()])
    );
    stop(cx);
    start(cx);
    assert_eq!(
        (offered(cx), debugged(cx)),
        (None, vec!["card-debug: Attach".to_string()])
    );
    stop(cx);
    let saved = xm_project::Session::load(&sessions.0, &real).unwrap();
    let choice = xm_project::DebugChoice {
        root: real.clone(),
        owner: "cards".into(),
        debugger: "card-debug".into(),
        configuration: "Attach".into(),
    };
    assert_eq!(saved.debug_choices, [choice]);

    // Start Debugging With... asks again.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.start_debugging_with(window, cx);
    });
    assert_eq!(offered(cx).unwrap(), all);
    cx.simulate_input("deal");
    cx.simulate_keystrokes("enter");
    assert_eq!(debugged(cx), ["deck-debug: Deal"]);
    stop(cx);

    // A choice that is not there any more is asked for again.
    cx.update(|_, cx| {
        let registry = cx.default_global::<DebuggerRegistry>();
        let kept = registry.debuggers()[0].clone();
        registry.unregister_owner("cards");
        registry.register(kept);
    });
    start(cx);
    assert_eq!(offered(cx).unwrap(), all[..2]);
    cx.simulate_keystrokes("escape");
}

#[gpui::test]
fn the_line_the_debugged_program_is_stopped_on_is_shown_until_it_runs_again(
    cx: &mut TestAppContext,
) {
    use xm_editor::MarkerIcon;
    use xm_project::Breakpoint;

    let folder = TestFolder::new("debug-stop", &["a.card", "b.card"]);
    let real = folder.0.canonicalize().unwrap();
    let (a, b) = (real.join("a.card"), real.join("b.card"));
    std::fs::write(&b, "one\ntwo\nthree\nfour\n").unwrap();
    let (workspace, cx) = open_workspace(cx);
    cx.update(|_, cx| {
        let languages = cx.default_global::<LanguageIdRegistry>();
        languages.register("cards", "card", |name| name.ends_with(".card").then_some(5));
        cx.default_global::<BreakpointLanguages>()
            .register("cards", "card");
        let debugger = DeclaredDebugger {
            owner: "cards".into(),
            owner_name: "Cards".into(),
            id: "card-debug".into(),
            languages: vec!["card".into()],
            program: fake_debug_adapter().to_string_lossy().into_owned(),
            // The program stops on the third line of the other file as it starts.
            args: vec![format!("--stop={}:3", b.display())],
            configurations: vec![DeclaredDebugConfiguration {
                name: "Debug card".into(),
                start: DebugStart::Launch,
                arguments: std::rc::Rc::new(|_| serde_json::Value::Null),
            }],
            launch: DebugLaunchFields::default(),
        };
        cx.default_global::<DebuggerRegistry>().register(debugger);
    });
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&real, window, cx).unwrap();
        workspace.open_file(&a, window, cx);
    });
    cx.run_until_parked();
    // Waits for the adapter, a real process, until `done`.
    let wait = |done: &dyn Fn(&mut gpui::VisualTestContext) -> bool,
                cx: &mut gpui::VisualTestContext| {
        let start = std::time::Instant::now();
        while !done(cx) {
            assert!(start.elapsed() < std::time::Duration::from_secs(20));
            std::thread::sleep(std::time::Duration::from_millis(20));
            cx.run_until_parked();
        }
    };
    // What is known of the stop, but for the variables, which have a test of their own.
    let stop = |cx: &mut gpui::VisualTestContext| {
        let stop = workspace.read_with(cx, |workspace, _| workspace.debug_stop().cloned());
        stop.map(|stop| DebugStop {
            variables: DebugVariables::default(),
            ..stop
        })
    };
    let state = |cx: &mut gpui::VisualTestContext| {
        let sessions = workspace.read_with(cx, |workspace, _| workspace.debug_sessions());
        sessions.first().map(|session| session.state)
    };
    let status = |cx: &mut gpui::VisualTestContext| {
        let status = workspace.read_with(cx, |workspace, _| workspace.debug_status());
        status.map(|status| status.to_string())
    };
    // The file of the active tab, the line of its cursor, and the lines marked in `b`.
    let place = |cx: &mut gpui::VisualTestContext| {
        workspace.update(cx, |workspace, cx| {
            let editor = workspace.area.pane.read(cx).active_view().cloned().unwrap();
            let editor = editor.downcast::<Editor>().unwrap();
            let view = editor.entity_id();
            let mut files = workspace.open_files.iter();
            let file = files.find(|file| file.views.contains(&view)).unwrap();
            let name = file
                .path
                .file_name()
                .unwrap()
                .to_string_lossy()
                .into_owned();
            let editor = editor.read(cx);
            let cursor = editor.buffer().offset_to_point(editor.selection().head());
            let marked = workspace.document_of(&b, cx).map(|document| {
                let markers = document.read(cx).gutter_markers(STOPPED_LINE_MARKERS);
                let marker = |marker: &xm_editor::GutterMarker| {
                    assert_eq!(marker.look.icon, MarkerIcon::Glyph("▶".into()));
                    marker.line
                };
                markers.iter().map(marker).collect::<Vec<_>>()
            });
            (name, cursor.unwrap().line, marked)
        })
    };
    assert_eq!(place(cx), ("a.card".to_string(), 0, None));

    // Stopped: the adapter is asked where, and the place of the top frame is shown.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.start_debugging(window, cx)
    });
    wait(
        &|cx| stop(cx).is_some_and(|stop| !stop.threads.is_empty() && !stop.frames.is_empty()),
        cx,
    );
    let thread = |id: i64, name: &str| DebugThread {
        id,
        name: name.to_string(),
    };
    let frame = |id: i64, name: &str, file: Option<&std::path::Path>, line: usize| DebugFrame {
        id,
        name: name.to_string(),
        file: file.map(Into::into),
        line,
    };
    let stopped = DebugStop {
        reason: "breakpoint".into(),
        thread: Some(1),
        threads: vec![thread(1, "main"), thread(2, "worker")],
        frames: vec![
            frame(10, "inner", Some(&b), 2),
            frame(11, "outer", Some(&b), 0),
            frame(12, "start", None, 0),
        ],
        stacks: Vec::new(),
        chosen: Some((1, 0)),
        variables: DebugVariables::default(),
    };
    assert_eq!(stop(cx), Some(stopped));
    assert_eq!(state(cx), Some(DebugSessionState::Stopped));
    assert_eq!(status(cx).as_deref(), Some("Paused: Debug card"));
    assert_eq!(place(cx), ("b.card".to_string(), 2, Some(vec![2])));

    // Running again (the fake adapter says so when sent this breakpoint), nothing is
    // known of the stop, and the mark is gone.
    workspace.update(cx, |workspace, cx| {
        let go = Breakpoint {
            condition: Some("continue".into()),
            ..Breakpoint::at(0)
        };
        workspace.set_breakpoint(&a, go, cx);
    });
    wait(&|cx| state(cx) == Some(DebugSessionState::Running), cx);
    assert_eq!(stop(cx), None);
    assert_eq!(status(cx).as_deref(), Some("Debugging: Debug card"));
    assert_eq!(place(cx), ("b.card".to_string(), 2, Some(vec![])));

    // A session that ends while stopped takes the mark with it.
    workspace.update(cx, |workspace, _| workspace.stop_debugging());
    wait(&|cx| state(cx).is_none(), cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.start_debugging(window, cx)
    });
    wait(&|cx| place(cx).2 == Some(vec![2]), cx);
    workspace.update(cx, |workspace, _| workspace.stop_debugging());
    wait(&|cx| state(cx).is_none(), cx);
    assert_eq!((stop(cx), place(cx).2), (None, Some(vec![])));
}

#[gpui::test]
fn the_call_stack_of_a_stopped_program_is_listed_and_a_frame_goes_to_its_line(
    cx: &mut TestAppContext,
) {
    let folder = TestFolder::new("debug-call-stack", &["a.card", "b.card"]);
    let real = folder.0.canonicalize().unwrap();
    let (a, b) = (real.join("a.card"), real.join("b.card"));
    std::fs::write(&b, "one\ntwo\nthree\nfour\n").unwrap();
    let (workspace, cx) = open_workspace(cx);
    cx.update(|_, cx| {
        let languages = cx.default_global::<LanguageIdRegistry>();
        languages.register("cards", "card", |name| name.ends_with(".card").then_some(5));
        let debugger = DeclaredDebugger {
            owner: "cards".into(),
            owner_name: "Cards".into(),
            id: "card-debug".into(),
            languages: vec!["card".into()],
            program: fake_debug_adapter().to_string_lossy().into_owned(),
            // The program stops on the third line of the other file as it starts.
            args: vec![format!("--stop={}:3", b.display())],
            configurations: vec![DeclaredDebugConfiguration {
                name: "Debug card".into(),
                start: DebugStart::Launch,
                arguments: std::rc::Rc::new(|_| serde_json::Value::Null),
            }],
            launch: DebugLaunchFields::default(),
        };
        cx.default_global::<DebuggerRegistry>().register(debugger);
    });
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&real, window, cx).unwrap();
        workspace.open_file(&a, window, cx);
        workspace.select_panel(&DebugPanel::ID.into(), cx);
    });
    cx.run_until_parked();
    let panel = workspace.read_with(cx, |workspace, _| {
        let view = workspace.panel_view(DebugPanel::ID).unwrap().clone();
        view.downcast::<DebugPanel>().unwrap()
    });
    let call_stack =
        |cx: &mut gpui::VisualTestContext| panel.read_with(cx, |panel, cx| panel.call_stack(cx));
    // Waits for the adapter, a real process, until `done`.
    let wait = |done: &dyn Fn(&mut gpui::VisualTestContext) -> bool,
                cx: &mut gpui::VisualTestContext| {
        let start = std::time::Instant::now();
        while !done(cx) {
            assert!(start.elapsed() < std::time::Duration::from_secs(20));
            std::thread::sleep(std::time::Duration::from_millis(20));
            cx.run_until_parked();
        }
    };
    // The file of the active tab and the line of its cursor.
    let place = |cx: &mut gpui::VisualTestContext| {
        workspace.update(cx, |workspace, cx| {
            let editor = workspace.area.pane.read(cx).active_view().cloned().unwrap();
            let editor = editor.downcast::<Editor>().unwrap();
            let view = editor.entity_id();
            let mut files = workspace.open_files.iter();
            let file = files.find(|file| file.views.contains(&view)).unwrap();
            let name = file
                .path
                .file_name()
                .unwrap()
                .to_string_lossy()
                .into_owned();
            let editor = editor.read(cx);
            let cursor = editor.buffer().offset_to_point(editor.selection().head());
            (name, cursor.unwrap().line)
        })
    };
    let click = |selector: &'static str, cx: &mut gpui::VisualTestContext| {
        let bounds = cx.debug_bounds(selector).expect("the view shows it");
        cx.simulate_click(bounds.center(), gpui::Modifiers::default());
    };
    assert_eq!(call_stack(cx), []);
    assert!(cx.debug_bounds("call-stack-frame-1-0").is_none());

    // Stopped: the threads, and under the one that stopped its frames.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.start_debugging(window, cx)
    });
    wait(&|cx| call_stack(cx).len() == 5, cx);
    let thread = |id, name: &str, stopped| CallStackRow::Thread {
        id,
        name: name.to_string(),
        stopped,
    };
    // A frame, by its thread and index, with its place; `chosen` says which one is.
    let frame = |at: (i64, usize), name: &str, place: Option<&str>, chosen: (i64, usize)| {
        CallStackRow::Frame {
            thread: at.0,
            index: at.1,
            chosen: at == chosen,
            name: name.to_string(),
            place: place.map(ToString::to_string),
        }
    };
    let main = |chosen| {
        vec![
            thread(1, "main", true),
            frame((1, 0), "inner", Some("b.card:3"), chosen),
            frame((1, 1), "outer", Some("b.card:1"), chosen),
            frame((1, 2), "start", None, chosen),
            thread(2, "worker", false),
        ]
    };
    // The lines of `b` marked as the chosen frame's.
    let marked = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, cx| {
            let document = workspace.document_of(&b, cx).unwrap();
            let markers = document.read(cx).gutter_markers(CHOSEN_FRAME_MARKERS);
            markers.iter().map(|marker| marker.line).collect::<Vec<_>>()
        })
    };
    assert_eq!(call_stack(cx), main((1, 0)));
    assert_eq!(place(cx), ("b.card".to_string(), 2));
    assert_eq!(marked(cx), Vec::<usize>::new());

    // A click on a frame goes to its line, which is marked, and it is the chosen one;
    // one that is in no file goes nowhere.
    click("call-stack-frame-1-1", cx);
    assert_eq!(place(cx), ("b.card".to_string(), 0));
    assert_eq!((call_stack(cx), marked(cx)), (main((1, 1)), vec![0]));
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_file(&a, window, cx)
    });
    click("call-stack-frame-1-2", cx);
    assert_eq!(place(cx), ("a.card".to_string(), 0));
    assert_eq!(call_stack(cx), main((1, 1)));

    // Another thread, opened: its stack is asked for and listed; a frame of it is gone
    // to as any other. Closed, its frames are not listed.
    click("call-stack-thread-2", cx);
    wait(&|cx| call_stack(cx).len() == 6, cx);
    click("call-stack-frame-2-0", cx);
    let mut with_worker = main((2, 0));
    with_worker.push(frame((2, 0), "wait", Some("b.card:2"), (2, 0)));
    assert_eq!((call_stack(cx), marked(cx)), (with_worker, vec![1]));
    assert_eq!(place(cx), ("b.card".to_string(), 1));
    click("call-stack-thread-2", cx);
    assert_eq!(call_stack(cx).len(), 5);

    // Back on the line the program is stopped on, only that mark is there.
    click("call-stack-thread-1", cx);
    click("call-stack-frame-1-0", cx);
    assert_eq!(place(cx), ("b.card".to_string(), 2));
    assert_eq!((call_stack(cx), marked(cx)), (main((1, 0)), vec![]));
    click("call-stack-frame-1-1", cx);
    assert_eq!(marked(cx), [0]);

    // The session over, there is no call stack.
    workspace.update(cx, |workspace, _| workspace.stop_debugging());
    wait(&|cx| call_stack(cx).is_empty(), cx);
    assert_eq!(marked(cx), Vec::<usize>::new());
}

#[gpui::test]
fn the_stopped_program_continues_steps_and_is_paused_from_the_controls_by_the_tabs(
    cx: &mut TestAppContext,
) {
    let folder = TestFolder::new("debug-controls", &["a.card"]);
    let real = folder.0.canonicalize().unwrap();
    let a = real.join("a.card");
    std::fs::write(&a, "one\ntwo\nthree\nfour\nfive\n").unwrap();
    let (workspace, cx) = open_workspace(cx);
    cx.update(|_, cx| {
        let languages = cx.default_global::<LanguageIdRegistry>();
        languages.register("cards", "card", |name| name.ends_with(".card").then_some(5));
        let debugger = DeclaredDebugger {
            owner: "cards".into(),
            owner_name: "Cards".into(),
            id: "card-debug".into(),
            languages: vec!["card".into()],
            program: fake_debug_adapter().to_string_lossy().into_owned(),
            // The program stops on the first line as it starts.
            args: vec![format!("--stop={}:1", a.display())],
            configurations: vec![DeclaredDebugConfiguration {
                name: "Debug card".into(),
                start: DebugStart::Launch,
                arguments: std::rc::Rc::new(|_| serde_json::Value::Null),
            }],
            launch: DebugLaunchFields::default(),
        };
        cx.default_global::<DebuggerRegistry>().register(debugger);
    });
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&real, window, cx).unwrap();
        workspace.open_file(&a, window, cx);
    });
    // Waits for the adapter, a real process, until `done`.
    let wait = |done: &dyn Fn(&mut gpui::VisualTestContext) -> bool,
                cx: &mut gpui::VisualTestContext| {
        let start = std::time::Instant::now();
        while !done(cx) {
            assert!(start.elapsed() < std::time::Duration::from_secs(20));
            std::thread::sleep(std::time::Duration::from_millis(20));
            cx.run_until_parked();
        }
    };
    // Why the program is stopped, and the line of its innermost frame once it is known.
    let stopped = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, _| {
            let stop = workspace.debug_stop()?;
            Some((stop.reason.clone(), stop.frames.first()?.line))
        })
    };
    let stopped_at = |reason: &'static str, line| {
        move |cx: &mut gpui::VisualTestContext| stopped(cx) == Some((reason.to_string(), line))
    };
    let state = |cx: &mut gpui::VisualTestContext| {
        let sessions = workspace.read_with(cx, |workspace, _| workspace.debug_sessions());
        sessions.first().map(|session| session.state)
    };
    // Which of Continue, Pause, Step Over, Step Into and Step Out apply.
    // Their commands are handled just then, and otherwise disabled in the menu.
    let applying = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        let applying = workspace.read_with(cx, |workspace, _| {
            DebugControl::ALL.map(|control| workspace.debug_control_applies(control))
        });
        let commands: [&dyn gpui::Action; 5] = [
            &DebugContinue,
            &DebugPause,
            &DebugStepOver,
            &DebugStepInto,
            &DebugStepOut,
        ];
        let handled = |window: &mut Window, cx: &mut App| {
            commands.map(|command| window.is_action_available(command, cx))
        };
        assert_eq!(cx.update(handled), applying);
        applying
    };
    let control = |control, cx: &mut gpui::VisualTestContext| {
        workspace.update(cx, |workspace, _| workspace.debug_control(control));
    };
    let click = |selector: &'static str, cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        let bounds = cx.debug_bounds(selector).expect("the controls show it");
        cx.simulate_click(bounds.center(), gpui::Modifiers::default());
    };

    let says = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, _| {
            workspace.debug_state_text().map(|text| text.to_string())
        })
    };

    // Nothing debugged: nothing applies, and asking does nothing.
    assert_eq!(applying(cx), [false; 5]);
    control(DebugControl::StepOver, cx);
    assert!(cx.debug_bounds("debug-stop").is_none());

    // Stopped: all but Pause apply. A step is asked of the adapter, which says where the
    // program stopped next.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.start_debugging(window, cx)
    });
    wait(&stopped_at("breakpoint", 0), cx);
    assert_eq!(applying(cx), [true, false, true, true, true]);
    control(DebugControl::Pause, cx);
    assert_eq!(says(cx).as_deref(), Some("Paused on breakpoint"));
    click("debug-step-over", cx);
    wait(&stopped_at("step", 1), cx);
    assert_eq!(says(cx).as_deref(), Some("Paused after a step"));
    click("debug-step-into", cx);
    wait(&stopped_at("step", 3), cx);
    control(DebugControl::StepOut, cx);
    wait(&stopped_at("step", 2), cx);

    // Start Debugging continues it: it runs once the adapter accepts, and only Pause
    // applies.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.start_debugging(window, cx)
    });
    wait(&|cx| state(cx) == Some(DebugSessionState::Running), cx);
    assert_eq!(stopped(cx), None);
    assert_eq!(applying(cx), [false, true, false, false, false]);
    assert_eq!(says(cx), None);
    control(DebugControl::StepOver, cx);
    click("debug-pause", cx);
    wait(&stopped_at("pause", 2), cx);
    click("debug-continue", cx);
    wait(&|cx| state(cx) == Some(DebugSessionState::Running), cx);

    // Restarted, it is another session, stopped where the program starts.
    let id = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, _| workspace.selected_debug_session())
    };
    let before = id(cx);
    click("debug-restart", cx);
    wait(&stopped_at("breakpoint", 0), cx);
    assert!(id(cx).is_some() && id(cx) != before);

    // With several sessions it says which one it is, and they act on that one.
    let second = DeclaredDebugConfiguration {
        name: "Another".into(),
        start: DebugStart::Launch,
        arguments: std::rc::Rc::new(|_| serde_json::Value::Null),
    };
    let first = id(cx).unwrap();
    cx.update(|_, cx| {
        let registry = cx.default_global::<DebuggerRegistry>();
        let mut debugger = registry.debuggers()[0].clone();
        registry.unregister_owner("cards");
        debugger.configurations = vec![second];
        registry.register(debugger);
    });
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.start_debugging_with(window, cx)
    });
    let both = |cx: &mut gpui::VisualTestContext| {
        says(cx).as_deref() == Some("Another: Paused on breakpoint")
    };
    wait(&both, cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.select_debug_session(first, window, cx)
    });
    assert_eq!(
        says(cx).as_deref(),
        Some("Debug card: Paused on breakpoint")
    );
    click("debug-stop", cx);
    wait(
        &|cx| says(cx).as_deref() == Some("Paused on breakpoint"),
        cx,
    );
    let left = workspace.read_with(cx, |workspace, _| workspace.debug_sessions());
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].configuration, "Another");
    click("debug-stop", cx);
    wait(&|cx| state(cx).is_none(), cx);
    assert_eq!(applying(cx), [false; 5]);
}

#[gpui::test]
fn what_is_chosen_beside_the_tabs_is_run_stopped_and_debugged(cx: &mut TestAppContext) {
    let folder = TestFolder::new("run-controls", &["cards.toml", "a.card"]);
    let real = folder.0.canonicalize().unwrap();
    let file = real.join(USER_RUN_FILE);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let text = "[[compound]]\nname = \"All\"\nruns = [\"Deal\", \"Wait\"]\n";
    std::fs::write(&file, text).unwrap();
    let (workspace, cx) = open_workspace(cx);
    cx.update(|_, cx| {
        let kinds = cx.default_global::<ProjectKindRegistry>();
        let cards = |name: &str| name == "cards.toml";
        kinds.register("cards", "deck", cards).unwrap();
        let all = cx.default_global::<RunConfigurations>();
        all.register("cards", vec!["deck".into()], |_, _| {})
            .unwrap();
        let debugger = DeclaredDebugger {
            owner: "cards".into(),
            owner_name: "Cards".into(),
            id: "card-debug".into(),
            languages: vec!["card".into()],
            program: fake_debug_adapter().to_string_lossy().into_owned(),
            args: Vec::new(),
            configurations: Vec::new(),
            launch: DebugLaunchFields::default(),
        };
        cx.default_global::<DebuggerRegistry>().register(debugger);
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("run-start").is_none(), "nothing to run");
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&real, window, cx).unwrap();
    });
    // Waits for the roots to be found, and for the programs, real processes, until `done`.
    let wait = |done: &dyn Fn(&mut gpui::VisualTestContext) -> bool,
                cx: &mut gpui::VisualTestContext| {
        let start = std::time::Instant::now();
        while !done(cx) {
            assert!(start.elapsed() < std::time::Duration::from_secs(20));
            workspace.update(cx, |workspace, cx| {
                workspace.refresh_project_roots(cx);
                workspace.sync_run_roots(cx);
            });
            std::thread::sleep(std::time::Duration::from_millis(20));
            cx.run_until_parked();
        }
    };
    let found = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, _| {
            workspace.run_roots().any(|(owner, _)| owner == "cards")
        })
    };
    wait(&found, cx);
    cx.update(|_, cx| {
        let it = |id: &str, label: &str, debug| RunConfiguration {
            id: id.into(),
            label: label.into(),
            program: "sleep".into(),
            args: vec!["30".into()],
            cwd: None,
            env: Vec::new(),
            debug,
        };
        let debug = RunDebug {
            debugger: "card-debug".into(),
            start: DebugStart::Launch,
            arguments: serde_json::Value::Null,
            build: None,
        };
        let said = vec![it("deal", "Deal", Some(debug)), it("wait", "Wait", None)];
        assert!(
            cx.global_mut::<RunConfigurations>()
                .set("cards", &real, said)
        );
    });
    let chosen = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        workspace.read_with(cx, |workspace, cx| workspace.chosen_run(cx).unwrap().1)
    };
    let running = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, _| {
            let running = |run: &&RunState| run.status == RunStatus::Running;
            let runs = workspace.runs().filter(running);
            runs.map(|run| run.label.clone()).collect::<Vec<_>>()
        })
    };
    let click = |what: &'static str, cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        let bounds = cx.debug_bounds(what).expect(what);
        cx.simulate_click(bounds.center(), Modifiers::default());
        cx.run_until_parked();
    };

    // The first there is, until another is chosen in the menu.
    assert_eq!(chosen(cx), "All");
    click("run-choice", cx);
    let labels = workspace.read_with(cx, |workspace, cx| {
        let (menu, _) = workspace.header_menu.as_ref().unwrap();
        menu.read(cx).labels()
    });
    assert_eq!(labels, ["All", "Deal", "Wait"]);
    cx.simulate_keystrokes("down down down enter");
    assert_eq!(chosen(cx), "Wait");

    // It is run, and stopped with the same button. It does not say how it is debugged.
    click("run-start", cx);
    assert_eq!(running(cx), ["Wait"]);
    click("run-debug", cx);
    assert!(workspace.read_with(cx, |workspace, _| workspace.debug_sessions().is_empty()));
    click("run-stop", cx);
    wait(&|cx| running(cx).is_empty(), cx);

    // In a split they are once, at the top right, and the pane in use stays the same.
    let left = workspace.read_with(cx, |workspace, _| workspace.pane().clone());
    cx.simulate_keystrokes("cmd-\\");
    cx.run_until_parked();
    let right = workspace.read_with(cx, |workspace, _| workspace.pane().clone());
    assert_ne!(left, right);
    workspace.update(cx, |workspace, cx| workspace.activate_pane(&left, cx));
    let controls = |pane: &gpui::Entity<crate::Pane>, cx: &mut gpui::VisualTestContext| {
        pane.read_with(cx, |pane, _| pane.has_controls())
    };
    assert_eq!((controls(&left, cx), controls(&right, cx)), (false, true));
    click("run-choice", cx);
    cx.simulate_keystrokes("down down enter");
    assert_eq!(chosen(cx), "Deal");
    click("run-debug", cx);
    let debugged = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, _| {
            let sessions = workspace.debug_sessions();
            let running = |it: &&RunningDebugSession| it.state == DebugSessionState::Running;
            sessions.iter().filter(running).count()
        })
    };
    wait(&|cx| debugged(cx) == 1, cx);
    let active = workspace.read_with(cx, |workspace, _| workspace.pane().clone());
    assert_eq!(active, left);
    click("debug-stop", cx);
    wait(&|cx| debugged(cx) == 0, cx);

    // In a narrow pane the name gives way, and the tabs after it.
    cx.update(|_, cx| {
        let all = cx.global_mut::<RunConfigurations>();
        let mut said = all.of("cards", &real).unwrap().to_vec();
        said[0].label = "Deal every card of the deck, slowly".into();
        assert!(all.set("cards", &real, said));
    });
    cx.simulate_resize(gpui::size(px(740.0), px(600.0)));
    cx.run_until_parked();
    let area = workspace.read_with(cx, |workspace, _| workspace.area.bounds);
    let half = area.left() + area.size.width / 2.0;
    assert!(area.right() - half < px(210.0), "{area:?}");
    let name = cx.debug_bounds("run-choice").unwrap();
    let last = cx.debug_bounds("run-debug").unwrap();
    assert!(name.left() >= half + px(60.0), "{name:?}");
    assert!(last.right() <= area.right() && name.right() <= last.left());

    // Start Debugging on a file that is not debugged by itself, as its debugger has
    // nothing to start on a file: what is chosen is debugged, if it says how.
    cx.update(|_, cx| {
        let languages = cx.default_global::<LanguageIdRegistry>();
        languages.register("cards", "card", |name| name.ends_with(".card").then_some(5));
    });
    let start_debugging = |cx: &mut gpui::VisualTestContext| {
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_file(real.join("a.card"), window, cx);
            workspace.start_debugging(window, cx);
        });
    };
    start_debugging(cx);
    wait(&|cx| debugged(cx) == 1, cx);
    let sessions = workspace.read_with(cx, |workspace, _| workspace.debug_sessions());
    assert!(sessions[0].configuration.starts_with("Deal every card"));
    workspace.update(cx, |workspace, _| workspace.stop_debugging());
    wait(&|cx| debugged(cx) == 0, cx);
    workspace.update(cx, |workspace, cx| {
        let wait = RunChoice::Configuration {
            owner: "cards".into(),
            root: real.clone(),
            id: "wait".into(),
        };
        workspace.choose_run(wait, cx);
    });
    start_debugging(cx);
    let said = cx.update(|_, cx| {
        let center = NotificationCenter::global(cx).read(cx);
        let texts = center.shown().map(|(_, shown)| shown.text.to_string());
        texts.last()
    });
    let refusal = "A card file is not debugged by itself, and Wait does not say how it is \
                   debugged: choose something else beside the tabs.";
    assert_eq!(said.as_deref(), Some(refusal));
    assert_eq!(debugged(cx), 0);
}

#[gpui::test]
fn the_variables_of_the_chosen_frame_are_listed_and_asked_for_when_opened(cx: &mut TestAppContext) {
    let folder = TestFolder::new("debug-variables", &["a.card"]);
    let real = folder.0.canonicalize().unwrap();
    let a = real.join("a.card");
    std::fs::write(&a, "one\ntwo\nthree\n").unwrap();
    let (workspace, cx) = open_workspace(cx);
    cx.update(|_, cx| {
        let languages = cx.default_global::<LanguageIdRegistry>();
        languages.register("cards", "card", |name| name.ends_with(".card").then_some(5));
        let debugger = DeclaredDebugger {
            owner: "cards".into(),
            owner_name: "Cards".into(),
            id: "card-debug".into(),
            languages: vec!["card".into()],
            program: fake_debug_adapter().to_string_lossy().into_owned(),
            args: vec![format!("--stop={}:3", a.display())],
            configurations: vec![DeclaredDebugConfiguration {
                name: "Debug card".into(),
                start: DebugStart::Launch,
                arguments: std::rc::Rc::new(|_| serde_json::Value::Null),
            }],
            launch: DebugLaunchFields::default(),
        };
        cx.default_global::<DebuggerRegistry>().register(debugger);
    });
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&real, window, cx).unwrap();
        workspace.open_file(&a, window, cx);
        workspace.select_panel(&DebugPanel::ID.into(), cx);
    });
    cx.run_until_parked();
    let panel = workspace.read_with(cx, |workspace, _| {
        let view = workspace.panel_view(DebugPanel::ID).unwrap().clone();
        view.downcast::<DebugPanel>().unwrap()
    });
    // Each row as its depth, whether it is open, its name and its value.
    let variables = |cx: &mut gpui::VisualTestContext| {
        let rows = panel.read_with(cx, |panel, cx| panel.variables(cx));
        let row = |row: VariableRow| (row.depth, row.open, row.name, row.value);
        rows.into_iter().map(row).collect::<Vec<_>>()
    };
    let row = |depth: usize, open: Option<bool>, name: &str, value: &str| {
        (depth, open, name.to_string(), value.to_string())
    };
    // Waits for the adapter, a real process, until the variables are `listed`.
    let wait = |listed: &[(usize, Option<bool>, String, String)],
                cx: &mut gpui::VisualTestContext| {
        let start = std::time::Instant::now();
        while variables(cx) != listed {
            assert!(start.elapsed() < std::time::Duration::from_secs(20));
            std::thread::sleep(std::time::Duration::from_millis(20));
            cx.run_until_parked();
        }
    };
    let click = |selector: &'static str, cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        let bounds = cx.debug_bounds(selector).expect("the view shows it");
        cx.simulate_click(bounds.center(), gpui::Modifiers::default());
    };
    assert_eq!(variables(cx), []);

    // Stopped: the scopes of the innermost frame, the first open by itself, the costly
    // one not.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.start_debugging(window, cx)
    });
    let closed = [
        row(0, Some(true), "Locals", ""),
        row(1, None, "count", "3"),
        row(1, Some(false), "point", "Point"),
        row(0, Some(false), "Globals", ""),
    ];
    wait(&closed, cx);

    // What is in a variable or a scope is asked for when it is opened; a second click
    // closes it.
    click("variable-2", cx);
    let open = [
        row(0, Some(true), "Locals", ""),
        row(1, None, "count", "3"),
        row(1, Some(true), "point", "Point"),
        row(2, None, "x", "1"),
        row(2, None, "y", "2"),
        row(0, Some(false), "Globals", ""),
    ];
    wait(&open, cx);
    click("variable-5", cx);
    let mut with_globals = open.to_vec();
    with_globals[5].1 = Some(true);
    with_globals.push(row(1, None, "LIMIT", "10"));
    wait(&with_globals, cx);
    click("variable-2", cx);
    click("variable-0", cx);
    let only_globals = [
        row(0, Some(false), "Locals", ""),
        row(0, Some(true), "Globals", ""),
        row(1, None, "LIMIT", "10"),
    ];
    assert_eq!(variables(cx), only_globals);

    // Another frame chosen: its variables instead. There are fewer, and they come a moment
    // later, but the call stack under them stays where it is: a click that begins before
    // they are there and ends after is a click.
    let at = |selector: &'static str, cx: &mut gpui::VisualTestContext| {
        cx.debug_bounds(selector).expect("the view shows it")
    };
    let (inner, stack) = ("call-stack-frame-1-0", at("call-stack-frame-1-0", cx));
    click("call-stack-frame-1-1", cx);
    assert_eq!(at(inner, cx), stack);
    let (position, button) = (stack.center(), gpui::MouseButton::Left);
    cx.simulate_mouse_down(position, button, gpui::Modifiers::default());
    let outer = [row(0, Some(true), "Locals", ""), row(1, None, "total", "7")];
    wait(&outer, cx);
    assert_eq!(at(inner, cx), stack);
    cx.simulate_mouse_up(position, button, gpui::Modifiers::default());
    wait(&closed, cx);

    // More than there is room for: they scroll in their place, and the rest stays, also
    // when the panel is so low that all of it scrolls.
    workspace.update(cx, |workspace, cx| {
        let (_, stop) = workspace.debug_sessions[0].stop.as_mut().unwrap();
        let locals = stop.variables.children.get_mut(&100).unwrap();
        *locals = vec![locals[0].clone(); 100];
        cx.notify();
    });
    cx.run_until_parked();
    assert_eq!(at(inner, cx), stack);
    cx.simulate_resize(gpui::size(gpui::px(900.0), gpui::px(260.0)));
    cx.run_until_parked();
    let (place, stack) = (at("debug-variables", cx), at(inner, cx));
    assert!(at("variable-100", cx).top() > place.bottom());
    let delta = gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.0), gpui::px(-10_000.0)));
    cx.simulate_event(gpui::ScrollWheelEvent {
        position: place.center(),
        delta,
        ..Default::default()
    });
    assert!(at("variable-100", cx).bottom() <= place.bottom());
    assert_eq!(at(inner, cx), stack);

    // The program runs on: there are none.
    workspace.update(cx, |workspace, _| {
        workspace.debug_control(DebugControl::Continue)
    });
    wait(&[], cx);
}

/// Declares the languages `card` (`*.card`) and `dice` (`*.dice`) with a debugger each,
/// `Debug card` and `Debug dice`, on the fake adapter: their programs stop as they start,
/// on the third line of `card` and on the second of `dice`.
fn declare_game_debuggers(card: &std::path::Path, dice: &std::path::Path, cx: &mut App) {
    for (language, file, line) in [("card", card, 3), ("dice", dice, 2)] {
        let languages = cx.default_global::<LanguageIdRegistry>();
        let ending = format!(".{language}");
        languages.register("games", language, move |name| {
            name.ends_with(&ending).then_some(5)
        });
        let debugger = DeclaredDebugger {
            owner: "games".into(),
            owner_name: "Games".into(),
            id: format!("{language}-debug").into(),
            languages: vec![language.into()],
            program: fake_debug_adapter().to_string_lossy().into_owned(),
            args: vec![format!("--stop={}:{line}", file.display())],
            configurations: vec![DeclaredDebugConfiguration {
                name: format!("Debug {language}").into(),
                start: DebugStart::Launch,
                arguments: std::rc::Rc::new(|_| serde_json::Value::Null),
            }],
            launch: DebugLaunchFields::default(),
        };
        cx.default_global::<DebuggerRegistry>().register(debugger);
    }
}

#[gpui::test]
fn several_debug_sessions_run_at_once_and_the_selected_one_is_shown(cx: &mut TestAppContext) {
    use xm_project::DebugSessionId;

    let folder = TestFolder::new("debug-several", &["a.card", "b.dice"]);
    let real = folder.0.canonicalize().unwrap();
    let (card, dice) = (real.join("a.card"), real.join("b.dice"));
    for file in [&card, &dice] {
        std::fs::write(file, "one\ntwo\nthree\nfour\n").unwrap();
    }
    let (workspace, cx) = open_workspace(cx);
    cx.update(|_, cx| declare_game_debuggers(&card, &dice, cx));
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&real, window, cx).unwrap();
    });
    cx.run_until_parked();
    // Start Debugging would continue the stopped program of the selected session.
    let start_on = |file: &std::path::Path, cx: &mut gpui::VisualTestContext| {
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_file(file, window, cx);
            workspace.start_debugging_with(window, cx);
        });
    };
    let select = |id: u64, cx: &mut gpui::VisualTestContext| {
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.select_debug_session(DebugSessionId(id), window, cx);
        });
    };
    // The selected session, the status, and the lines marked as stopped on in each file.
    let shown = |cx: &mut gpui::VisualTestContext| {
        workspace.update(cx, |workspace, cx| {
            let marked = |file: &std::path::Path| {
                let document = workspace.document_of(file, cx);
                let lines = document.map(|document| {
                    let markers = document.read(cx).gutter_markers(STOPPED_LINE_MARKERS);
                    markers.iter().map(|marker| marker.line).collect::<Vec<_>>()
                });
                lines.unwrap_or_default()
            };
            let selected = workspace.selected_debug_session().map(|id| id.0);
            let status = workspace.debug_status().map(|status| status.to_string());
            (selected, status, marked(&card), marked(&dice))
        })
    };
    // Waits for the adapters, real processes, until what is shown is `wanted`.
    let wait = |selected: Option<u64>,
                status: Option<&str>,
                card: &[usize],
                dice: &[usize],
                cx: &mut gpui::VisualTestContext| {
        let wanted = (
            selected,
            status.map(str::to_string),
            card.to_vec(),
            dice.to_vec(),
        );
        let start = std::time::Instant::now();
        loop {
            cx.run_until_parked();
            let shown = shown(cx);
            if shown == wanted {
                return;
            }
            let waited = start.elapsed() < std::time::Duration::from_secs(20);
            assert!(waited, "shown {shown:?}, not {wanted:?}");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    };
    let sessions = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, _| workspace.debug_sessions())
    };
    let applies = |control: DebugControl, cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, _| workspace.debug_control_applies(control))
    };

    // One session, stopped: it is the selected one.
    start_on(&card, cx);
    wait(Some(1), Some("Paused: Debug card"), &[2], &[], cx);

    // Another is started while it goes on: it is selected, with an adapter of its own,
    // and the marks of the first one's stop go until that one is selected again.
    start_on(&dice, cx);
    assert_eq!(shown(cx).0, Some(2));
    wait(Some(2), Some("Paused: Debug dice (+1)"), &[], &[1], cx);
    let [first, second] = &sessions(cx)[..] else {
        panic!("not two sessions");
    };
    assert_eq!(
        (&*first.debugger, &*second.debugger),
        ("card-debug", "dice-debug")
    );
    assert_ne!(first.process, second.process);

    // What is being debugged already is not started again.
    start_on(&dice, cx);
    let said = cx.update(|_, cx| {
        let center = NotificationCenter::global(cx).read(cx);
        let texts = center.shown().map(|(_, shown)| shown.text.to_string());
        texts.last()
    });
    let refusal = "Debug dice is being debugged already: stop it first.";
    assert_eq!(said.as_deref(), Some(refusal));
    assert_eq!(sessions(cx).len(), 2);

    // The stop shown is that of the selected session, and a session that is over cannot
    // be selected.
    select(1, cx);
    wait(Some(1), Some("Paused: Debug card (+1)"), &[2], &[], cx);
    let frames = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, _| {
            let stop = workspace.debug_stop().unwrap();
            stop.frames[0].file.clone()
        })
    };
    assert_eq!(frames(cx).as_deref(), Some(&*card));
    select(7, cx);
    assert_eq!(shown(cx).0, Some(1));

    // The controls are for the selected session: the second steps, and is selected again
    // when its program has stopped, although the first was selected meanwhile.
    select(2, cx);
    assert!(applies(DebugControl::StepOver, cx));
    workspace.update(cx, |workspace, _| {
        workspace.debug_control(DebugControl::StepOver)
    });
    select(1, cx);
    assert_eq!(shown(cx).0, Some(1));
    wait(Some(2), Some("Paused: Debug dice (+1)"), &[], &[2], cx);
    assert_eq!(frames(cx).as_deref(), Some(&*dice));

    // Stop Debugging ends the selected session only: the other takes its place.
    workspace.update(cx, |workspace, _| workspace.stop_debugging());
    wait(Some(1), Some("Paused: Debug card"), &[2], &[], cx);
    let [left] = &sessions(cx)[..] else {
        panic!("not one session");
    };
    assert_eq!(
        (left.id, left.state),
        (DebugSessionId(1), DebugSessionState::Stopped)
    );
    assert!(applies(DebugControl::Continue, cx));

    workspace.update(cx, |workspace, _| workspace.stop_debugging());
    wait(None, None, &[], &[], cx);
    assert!(sessions(cx).is_empty());
}

#[gpui::test]
fn the_debug_panel_lists_the_debug_sessions_to_select_stop_and_restart_each(
    cx: &mut TestAppContext,
) {
    use xm_project::DebugSessionId;

    let folder = TestFolder::new("debug-session-rows", &["a.card", "b.dice"]);
    let real = folder.0.canonicalize().unwrap();
    let (card, dice) = (real.join("a.card"), real.join("b.dice"));
    for file in [&card, &dice] {
        std::fs::write(file, "one\ntwo\nthree\nfour\n").unwrap();
    }
    let (workspace, cx) = open_workspace(cx);
    cx.update(|_, cx| declare_game_debuggers(&card, &dice, cx));
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&real, window, cx).unwrap();
        workspace.select_panel(&DebugPanel::ID.into(), cx);
    });
    cx.run_until_parked();
    let panel = workspace.read_with(cx, |workspace, _| {
        let view = workspace.panel_view(DebugPanel::ID).unwrap().clone();
        view.downcast::<DebugPanel>().unwrap()
    });
    // Start Debugging would continue the stopped program of the selected session.
    let start_on = |file: &std::path::Path, cx: &mut gpui::VisualTestContext| {
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_file(file, window, cx);
            workspace.start_debugging_with(window, cx);
        });
    };
    let rows =
        |cx: &mut gpui::VisualTestContext| panel.read_with(cx, |panel, cx| panel.sessions(cx));
    let row = |id: u64, name: &str, selected: bool| SessionRow {
        id: DebugSessionId(id),
        name: name.to_string(),
        state: DebugSessionState::Stopped,
        selected,
    };
    // Waits for the adapters, real processes, until the panel lists `wanted`.
    let wait = |wanted: &[SessionRow], cx: &mut gpui::VisualTestContext| {
        let start = std::time::Instant::now();
        loop {
            cx.run_until_parked();
            let rows = rows(cx);
            if rows == wanted {
                return;
            }
            let waited = start.elapsed() < std::time::Duration::from_secs(20);
            assert!(waited, "listed {rows:?}, not {wanted:?}");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    };
    let click = |selector: &str, cx: &mut gpui::VisualTestContext| {
        let selector: &'static str = selector.to_string().leak();
        let bounds = cx.debug_bounds(selector).expect("the view shows it");
        cx.simulate_click(bounds.center(), gpui::Modifiers::default());
    };
    // Where the top frame of the call stack listed is.
    let top = |cx: &mut gpui::VisualTestContext| {
        let stack = panel.read_with(cx, |panel, cx| panel.call_stack(cx));
        stack.into_iter().find_map(|row| match row {
            CallStackRow::Frame { place, .. } => place,
            CallStackRow::Thread { .. } => None,
        })
    };
    // Waits until the call stack listed has `wanted` on top: the frames of a session
    // arrive after its row says that it has stopped.
    let wait_top = |wanted: &str, cx: &mut gpui::VisualTestContext| {
        let start = std::time::Instant::now();
        loop {
            cx.run_until_parked();
            let top = top(cx);
            if top.as_deref() == Some(wanted) {
                return;
            }
            let waited = start.elapsed() < std::time::Duration::from_secs(20);
            assert!(waited, "the top frame is {top:?}, not {wanted:?}");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    };
    assert_eq!(rows(cx), []);
    assert!(cx.debug_bounds("debug-session-1").is_none());

    // The sessions are listed as they are started, with which is selected.
    start_on(&card, cx);
    wait(&[row(1, "Debug card", true)], cx);
    start_on(&dice, cx);
    wait(
        &[row(1, "Debug card", false), row(2, "Debug dice", true)],
        cx,
    );
    wait_top("b.dice:2", cx);

    // A click selects one: the call stack is its.
    click("debug-session-1", cx);
    assert_eq!(
        rows(cx),
        [row(1, "Debug card", true), row(2, "Debug dice", false)]
    );
    wait_top("a.card:3", cx);

    // Its Stop ends that one alone, and does not select it.
    click("debug-session-stop-2", cx);
    assert_eq!(rows(cx)[0], row(1, "Debug card", true));
    wait(&[row(1, "Debug card", true)], cx);

    // Its Restart ends it and starts it again, as a new session, which is selected.
    start_on(&dice, cx);
    wait(
        &[row(1, "Debug card", false), row(3, "Debug dice", true)],
        cx,
    );
    click("debug-session-restart-1", cx);
    assert!(rows(cx)[1].selected);
    wait(
        &[row(3, "Debug dice", false), row(4, "Debug card", true)],
        cx,
    );
    wait_top("a.card:3", cx);

    click("debug-session-stop-4", cx);
    wait(&[row(3, "Debug dice", true)], cx);
    click("debug-session-stop-3", cx);
    wait(&[], cx);
}

#[gpui::test]
fn what_a_debug_session_prints_is_kept_in_an_output_channel(cx: &mut TestAppContext) {
    let folder = TestFolder::new("debug-output", &["a.card"]);
    let real = folder.0.canonicalize().unwrap();
    let a = real.join("a.card");
    let (workspace, cx) = open_workspace(cx);
    cx.update(|_, cx| {
        let languages = cx.default_global::<LanguageIdRegistry>();
        languages.register("cards", "card", |name| name.ends_with(".card").then_some(5));
        let debugger = DeclaredDebugger {
            owner: "cards".into(),
            owner_name: "Cards".into(),
            id: "card-debug".into(),
            languages: vec!["card".into()],
            program: fake_debug_adapter().to_string_lossy().into_owned(),
            args: vec!["--chatty".into()],
            configurations: vec![DeclaredDebugConfiguration {
                name: "Debug card".into(),
                start: DebugStart::Launch,
                arguments: std::rc::Rc::new(|_| serde_json::Value::Null),
            }],
            launch: DebugLaunchFields::default(),
        };
        cx.default_global::<DebuggerRegistry>().register(debugger);
    });
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&real, window, cx).unwrap();
        workspace.open_file(&a, window, cx);
    });
    // (title, text) of each channel.
    let channels = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, cx| {
            let channels = cx.default_global::<OutputChannels>();
            let shown = |(id, title): (&SharedString, &SharedString)| {
                (title.to_string(), channels.text(id).unwrap())
            };
            channels.iter().map(shown).collect::<Vec<_>>()
        })
    };
    // Waits for the adapter, a real process, until `done`.
    let wait = |done: &dyn Fn(&mut gpui::VisualTestContext) -> bool,
                cx: &mut gpui::VisualTestContext| {
        let start = std::time::Instant::now();
        while !done(cx) {
            assert!(start.elapsed() < std::time::Duration::from_secs(20));
            std::thread::sleep(std::time::Duration::from_millis(20));
            cx.run_until_parked();
        }
    };
    let sessions = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, _| workspace.debug_sessions().len())
    };
    // Whether the only channel has all the session prints.
    let printed = |cx: &mut gpui::VisualTestContext| {
        let all = channels(cx);
        let [(title, text)] = &all[..] else {
            panic!("not one channel: {} of them", all.len());
        };
        assert_eq!(title, "Debug: Debug card");
        assert!(!text.contains("a measure"), "telemetry is not for the user");
        text.contains("hello\n") && text.contains("the fake adapter warns\n")
    };
    assert_eq!(channels(cx), []);

    // What the program prints and what the adapter prints on its standard error are in
    // a channel named after what is debugged.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.start_debugging(window, cx)
    });
    wait(&printed, cx);

    // It can still be read when the session has ended.
    workspace.update(cx, |workspace, _| workspace.stop_debugging());
    wait(&|cx| sessions(cx) == 0, cx);
    assert!(printed(cx));

    // Until something is debugged again: then there is only the channel of that.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.start_debugging(window, cx)
    });
    wait(&printed, cx);

    // They go with the folder.
    workspace.update(cx, |workspace, cx| workspace.stop_debug_sessions(cx));
    assert_eq!(channels(cx), []);
}

#[gpui::test]
fn a_project_that_is_deleted_is_not_asked_about_again(cx: &mut TestAppContext) {
    use std::{cell::RefCell, rc::Rc};
    let files = ["cards.toml", "box/cards.toml", "box/ace.card"];
    let folder = TestFolder::new("deleted-root", &files);
    let home = folder.0.canonicalize().unwrap();
    let boxed = home.join("box");
    let (workspace, cx) = open_workspace(cx);
    // The folders the provider of the tests is asked about, and that of what can be run.
    let asked: Rc<RefCell<[Vec<std::path::PathBuf>; 2]>> = Rc::default();
    cx.update(|_, cx| {
        let kinds = cx.default_global::<ProjectKindRegistry>();
        let marks = |name: &str| name == "cards.toml";
        kinds.register("acme", "cards", marks).unwrap();
        let of_tests = asked.clone();
        let ask = move |request, _: &mut App| match request {
            TestRequest::Discover { root, .. } => of_tests.borrow_mut()[0].push(root),
            other => panic!("{other:?}"),
        };
        let tests = cx.default_global::<Tests>();
        tests.register("acme", vec!["cards".into()], ask).unwrap();
        let of_runs = asked.clone();
        let ask = move |request: RunDiscovery, _: &mut App| {
            of_runs.borrow_mut()[1].push(request.root);
        };
        let runs = cx.default_global::<RunConfigurations>();
        runs.register("acme", vec!["cards".into()], ask).unwrap();
    });
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap();
    });
    // Does what the workspace does every `WATCH_INTERVAL` until both were asked about all of
    // `expected`, and gives what they were asked.
    let settle = |cx: &mut gpui::VisualTestContext, expected: &[&std::path::PathBuf]| {
        let start = std::time::Instant::now();
        loop {
            workspace.update(cx, |workspace, cx| {
                workspace.refresh_project_roots(cx);
                workspace.sync_test_roots(cx);
                workspace.sync_run_roots(cx);
            });
            cx.run_until_parked();
            let has_all =
                |asked: &Vec<std::path::PathBuf>| expected.iter().all(|root| asked.contains(root));
            if asked.borrow().iter().all(has_all) {
                return std::mem::take(&mut *asked.borrow_mut());
            }
            let asked = asked.borrow();
            assert!(start.elapsed().as_secs() < 10, "asked {asked:?}");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    };
    settle(cx, &[&home, &boxed]);

    // A file of a project that stays is written: it is asked about again.
    std::fs::write(boxed.join("ace.card"), "more").unwrap();
    settle(cx, &[&home, &boxed]);

    // One is deleted at once, as by moving it to the trash. The other is asked about again.
    let trash = TestFolder::new("deleted-root-trash", &["readme.md"]);
    std::fs::rename(&boxed, trash.0.join("box")).unwrap();
    for asked in settle(cx, &[&home]) {
        assert!(!asked.contains(&boxed), "asked {asked:?}");
    }
    // Only its marker: the folder is still there, and is no project.
    std::fs::rename(trash.0.join("box"), &boxed).unwrap();
    settle(cx, &[&home, &boxed]);
    std::fs::remove_file(boxed.join("cards.toml")).unwrap();
    for asked in settle(cx, &[&home]) {
        assert!(!asked.contains(&boxed), "asked {asked:?}");
    }
}

#[gpui::test]
fn what_is_known_of_a_project_stays_while_a_window_has_it(cx: &mut TestAppContext) {
    let cards = TestFolder::new("shared-roots", &["cards.toml"]);
    let plain = TestFolder::new("shared-roots-none", &["readme.md"]);
    // The user's own configurations are the folder's, and shared too.
    let own = "[[run]]\nname = \"Mine\"\nprogram = \"mine\"\n";
    std::fs::create_dir_all(cards.0.join(".xmide")).unwrap();
    std::fs::write(cards.0.join(USER_RUN_FILE), own).unwrap();
    let home = cards.0.canonicalize().unwrap();
    let (first, cx) = open_workspace(cx);
    cx.update(|_, cx| {
        let kinds = cx.default_global::<ProjectKindRegistry>();
        let marks = |name: &str| name == "cards.toml";
        kinds.register("acme", "cards", marks).unwrap();
        let kinds = || vec!["cards".to_owned()];
        let tests = cx.default_global::<Tests>();
        tests.register("acme", kinds(), |_, _| {}).unwrap();
        let runs = cx.default_global::<RunConfigurations>();
        runs.register("acme", kinds(), |_, _| {}).unwrap();
    });
    let second = cx.update(|_, cx| {
        let build = |window: &mut Window, cx: &mut App| cx.new(|cx| Workspace::new(window, cx));
        cx.open_window(Default::default(), build).unwrap()
    });
    let mut second_cx = gpui::VisualTestContext::from_window(second.into(), cx);
    let second = second.root(cx).unwrap();
    let open = |workspace: &Entity<Workspace>,
                folder: &TestFolder,
                roots: &[(&str, &str)],
                cx: &mut gpui::VisualTestContext| {
        workspace.update_in(cx, |it, window, cx| {
            it.open_folder(&folder.0, window, cx).unwrap();
        });
        expect_project_roots(workspace, roots, cx);
        workspace.update(cx, |it, cx| {
            it.sync_test_roots(cx);
            it.sync_run_roots(cx);
        });
    };
    let root = [("", "acme/cards")];
    open(&first, &cards, &root, cx);
    open(&second, &cards, &root, &mut second_cx);

    // What the provider says, a run of the test and what it printed.
    cx.update(|_, cx| {
        let item = xm_tests::TestItem {
            id: "ace".into(),
            parent: None,
            label: "Ace".into(),
            file: None,
            line: None,
        };
        let tests = cx.global_mut::<Tests>().explorer_mut();
        assert!(tests.set_items("acme", &home, vec![item]));
        let run = run_tests("acme", &home, Vec::new(), cx).expect("a run");
        assert!(test_output("acme", run, "dealt\n", cx));
        assert!(finish_test_run("acme", run, cx));
        let deal = RunConfiguration {
            id: "deal".into(),
            label: "Deal".into(),
            program: "deal".into(),
            args: Vec::new(),
            cwd: None,
            env: Vec::new(),
            debug: None,
        };
        let runs = cx.global_mut::<RunConfigurations>();
        assert!(runs.set("acme", &home, vec![deal]));
    });
    // (the tests, the runs of them, the plugin's configurations, the user's, the output)
    let known = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, cx| {
            let tests = cx.global::<Tests>().explorer();
            let runs = cx.global::<RunConfigurations>();
            let of = |owner| runs.of(owner, &home).map_or(0, <[_]>::len);
            let channels = cx.global::<OutputChannels>().iter();
            (
                tests
                    .roots()
                    .map(|root| root.items().count())
                    .sum::<usize>(),
                tests.runs().count(),
                of("acme"),
                of(USER_RUN_OWNER),
                channels.filter(|(id, _)| id.starts_with("tests:")).count(),
            )
        })
    };
    let all = (1, 1, 1, 1, 1);
    assert_eq!(known(cx), all);

    // One of the windows opens another folder, and then this one again.
    open(&second, &plain, &[], &mut second_cx);
    assert_eq!(known(cx), all);
    open(&second, &cards, &root, &mut second_cx);
    assert_eq!(known(cx), all);
    // It sees first that the project is gone, and that it is back.
    std::fs::rename(home.join("cards.toml"), home.join("aside")).unwrap();
    expect_project_roots(&second, &[], &mut second_cx);
    second.update(&mut second_cx, |it, cx| {
        it.sync_test_roots(cx);
        it.sync_run_roots(cx);
    });
    assert_eq!(known(cx), all);
    std::fs::rename(home.join("aside"), home.join("cards.toml")).unwrap();
    expect_project_roots(&second, &root, &mut second_cx);
    second.update(&mut second_cx, |it, cx| {
        it.sync_test_roots(cx);
        it.sync_run_roots(cx);
    });
    // It closes.
    let closes = second.update_in(&mut second_cx, |it, window, cx| {
        it.window_should_close(window, cx)
    });
    assert!(closes);
    assert_eq!(known(cx), all);

    // The last window leaves the folder: nothing is kept.
    open(&first, &plain, &[], cx);
    assert_eq!(known(cx), (0, 0, 0, 0, 0));
    // Found again, it starts anew.
    open(&first, &cards, &root, cx);
    assert_eq!(known(cx), (0, 0, 0, 1, 0));
}

#[gpui::test]
fn the_tests_of_the_project_roots_are_asked_of_their_providers(cx: &mut TestAppContext) {
    use std::{cell::RefCell, rc::Rc};
    let files = [
        "cards.toml",
        "box/cards.toml",
        "Cargo.toml",
        "docs/readme.md",
    ];
    let folder = TestFolder::new("test-roots", &files);
    // As the workspace names it: the system's temporary folder is behind a link.
    let home = folder.0.canonicalize().unwrap();
    let (workspace, cx) = open_workspace(cx);
    let asked: Rc<RefCell<Vec<TestRequest>>> = Rc::default();
    cx.update(|_, cx| {
        let registry = cx.default_global::<ProjectKindRegistry>();
        let cards = |name: &str| name == "cards.toml";
        registry.register("acme", "cards", cards).unwrap();
        let cargo = |name: &str| name == "Cargo.toml";
        registry.register("acme", "cargo", cargo).unwrap();
        // The provider of the tests of one of its kinds, once.
        let tests = cx.default_global::<Tests>();
        let asked = asked.clone();
        let ask = move |request, _: &mut App| asked.borrow_mut().push(request);
        tests.register("acme", vec!["cards".into()], ask).unwrap();
        assert!(tests.register("acme", Vec::new(), |_, _| {}).is_err());
    });
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap();
    });
    // The roots with tests in the model, as folders, and what was asked since the last
    // time, without repeats: once what the workspace does every `WATCH_INTERVAL` has made
    // `done` true.
    let roots = |cx: &mut gpui::VisualTestContext| -> Vec<std::path::PathBuf> {
        let root = |root: &TestRoot| root.root().to_path_buf();
        cx.update(|_, cx| cx.global::<Tests>().explorer().roots().map(root).collect())
    };
    let settle = |cx: &mut gpui::VisualTestContext,
                  done: &dyn Fn(&[TestRequest], usize) -> bool| {
        let start = std::time::Instant::now();
        loop {
            workspace.update(cx, |workspace, cx| {
                workspace.refresh_project_roots(cx);
                workspace.sync_test_roots(cx);
            });
            cx.run_until_parked();
            let mut requests = asked.borrow().clone();
            requests.dedup();
            let known = roots(cx).len();
            if done(&requests, known) {
                asked.borrow_mut().clear();
                return requests;
            }
            assert!(
                start.elapsed().as_secs() < 10,
                "asked {requests:?}, {known} roots"
            );
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    };
    let discover = |path: &str| TestRequest::Discover {
        root: match path {
            "" => home.clone(),
            path => home.join(path),
        },
        kind: "cards".into(),
    };
    let both = [discover(""), discover("box")];

    // Each root of that kind is in the model, and the provider asked for its tests; a
    // root of a kind nobody finds tests in is not.
    let first = settle(cx, &|asked, roots| asked.len() >= 2 && roots == 2);
    assert_eq!(first[..2], both);
    assert_eq!(roots(cx), [home.clone(), home.join("box")]);

    // Tests: Refresh asks again, and so does a change in the files of the folder.
    cx.dispatch_action(RefreshTests);
    assert_eq!(settle(cx, &|asked, _| !asked.is_empty())[..2], both);
    std::fs::write(home.join("box/more.toml"), "").unwrap();
    assert_eq!(settle(cx, &|asked, _| !asked.is_empty())[..2], both);
    // Also one that another program writes into.
    std::thread::sleep(std::time::Duration::from_millis(1000));
    settle(cx, &|_, _| true);
    std::fs::write(home.join("docs/readme.md"), "more").unwrap();
    assert_eq!(settle(cx, &|asked, _| !asked.is_empty())[..2], both);

    // A run is asked of the provider of its root, and so is its end while it is going.
    let boxed = home.join("box");
    let run = cx.update(|_, cx| {
        assert_eq!(run_tests("acme", &home.join("docs"), Vec::new(), cx), None);
        assert_eq!(run_tests("other", &boxed, Vec::new(), cx), None);
        let run = run_tests("acme", &boxed, vec!["deck".into()], cx).expect("a run");
        cancel_test_run(run, cx);
        let tests = cx.global_mut::<Tests>().explorer_mut();
        assert!(tests.finish("acme", run));
        cancel_test_run(run, cx);
        run
    });
    let run_asked = [
        TestRequest::Run {
            run,
            root: boxed.clone(),
            tests: vec!["deck".into()],
        },
        TestRequest::Cancel(run),
    ];
    assert_eq!(*asked.borrow(), run_asked);
    asked.borrow_mut().clear();

    // A single test is debugged by a provider that says it can: a run of that test, in
    // which what the provider says to debug is taken once, and only from it.
    let run = cx.update(|_, cx| {
        let item = |id: &str, parent: Option<&str>, label: &str| xm_tests::TestItem {
            id: id.into(),
            parent: parent.map(Into::into),
            label: label.into(),
            file: None,
            line: None,
        };
        let items = vec![
            item("deck", None, "Deck"),
            item("deck::ace", Some("deck"), "Ace"),
        ];
        let tests = cx.global_mut::<Tests>();
        assert!(tests.explorer_mut().set_items("acme", &boxed, items));
        assert!(!tests.debugs("acme"));
        assert_eq!(debug_test("acme", &boxed, "deck::ace", cx), None);
        let tests = cx.global_mut::<Tests>();
        tests.set_debugs("acme");
        assert!(tests.debugs("acme") && !tests.debugs("other"));
        assert_eq!(debug_test("acme", &boxed, "deck", cx), None);
        assert_eq!(debug_test("acme", &boxed, "deck::two", cx), None);
        let run = debug_test("acme", &boxed, "deck::ace", cx).expect("a run");
        let tests = cx.global_mut::<Tests>();
        assert_eq!(tests.take_debugged("other", run), None);
        let taken = tests.take_debugged("acme", run);
        assert_eq!(taken, Some((boxed.clone(), "Ace".to_string())));
        assert_eq!(tests.take_debugged("acme", run), None);
        assert!(tests.explorer_mut().finish("acme", run));
        // Finished before the provider said what to debug, nothing is taken.
        let late = debug_test("acme", &boxed, "deck::ace", cx).expect("a run");
        let tests = cx.global_mut::<Tests>();
        assert!(tests.explorer_mut().finish("acme", late));
        assert_eq!(tests.take_debugged("acme", late), None);
        run
    });
    let debug_asked = TestRequest::Debug {
        run,
        root: boxed.clone(),
        test: "deck::ace".into(),
    };
    assert_eq!(asked.borrow()[0], debug_asked);
    asked.borrow_mut().clear();

    // A root that is no longer one leaves the model, and all of them with the folder.
    std::fs::remove_file(boxed.join("cards.toml")).unwrap();
    settle(cx, &|_, roots| roots == 1);
    assert_eq!(roots(cx), std::slice::from_ref(&home));
    workspace.update_in(cx, |workspace, window, cx| {
        workspace
            .open_folder(home.join("docs"), window, cx)
            .unwrap();
    });
    assert!(roots(cx).is_empty());
}

#[gpui::test]
fn a_click_on_a_group_of_tests_whose_file_is_being_read_leaves_it_open(cx: &mut TestAppContext) {
    let folder = TestFolder::new("tests-slow-group", &["cards.toml"]);
    let home = folder.0.canonicalize().unwrap();
    let cards = home.join("cards.toml");
    std::fs::write(&cards, "deck\nace\n").unwrap();
    let (workspace, cx) = open_workspace(cx);
    cx.update(|_, cx| {
        let registry = cx.default_global::<ProjectKindRegistry>();
        let marks = |name: &str| name == "cards.toml";
        registry.register("acme", "cards", marks).unwrap();
        let tests = cx.default_global::<Tests>();
        let ask = |_, _: &mut App| {};
        tests.register("acme", vec!["cards".into()], ask).unwrap();
    });
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap();
        workspace.select_panel(&TestsPanel::ID.into(), cx);
    });
    let start = std::time::Instant::now();
    while workspace.read_with(cx, |workspace, _| workspace.test_roots().count()) == 0 {
        assert!(start.elapsed() < std::time::Duration::from_secs(10));
        std::thread::sleep(std::time::Duration::from_millis(20));
        workspace.update(cx, |workspace, cx| {
            workspace.refresh_project_roots(cx);
            workspace.sync_test_roots(cx);
        });
        cx.run_until_parked();
    }
    // A group that is written somewhere, on line 2, with a test in it.
    let item = |id: &str, parent: Option<&str>, line| TestItem {
        id: id.into(),
        parent: parent.map(Into::into),
        label: id.into(),
        file: Some(cards.clone()),
        line: Some(line),
    };
    let items = vec![item("deck", None, 1), item("ace", Some("deck"), 0)];
    cx.update(|_, cx| {
        let tests = cx.global_mut::<Tests>().explorer_mut();
        assert!(tests.set_items("acme", &home, items));
    });
    let panel = workspace.read_with(cx, |workspace, _| {
        let view = workspace.panel_view(TestsPanel::ID).unwrap().clone();
        view.downcast::<TestsPanel>().unwrap()
    });
    let open = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        let rows = panel.read_with(cx, |panel, cx| panel.rows(cx));
        let rows = rows.into_iter().map(|row| (row.label, row.open));
        rows.skip(1).collect::<Vec<_>>()
    };
    let shown = [("deck".to_string(), Some(true)), ("ace".to_string(), None)];
    assert_eq!(open(cx), shown);

    // Its file takes time: the click shows the tab, which says so, and the group stays
    // as it was; the cursor is on its line once the file is read.
    use_slow_files(&workspace, &[], cx);
    let bounds = cx.debug_bounds("test-row-1").expect("the panel shows it");
    cx.simulate_click(bounds.center(), gpui::Modifiers::default());
    let (tabs, message) = tabs_and_message(&workspace, cx);
    assert_eq!(tabs.last().map(String::as_str), Some("cards.toml"));
    assert_eq!(message.as_deref(), Some("Opening…"));
    assert_eq!(open(cx), shown);
    pass_time(300, cx);
    assert_eq!(tabs_and_message(&workspace, cx).1, None);
    let line = workspace.update(cx, |workspace, cx| {
        let editor = workspace.area.pane.read(cx).active_view().cloned().unwrap();
        let editor = editor.downcast::<Editor>().unwrap();
        let editor = editor.read(cx);
        let cursor = editor.buffer().offset_to_point(editor.selection().head());
        cursor.unwrap().line
    });
    assert_eq!(line, 1);
    assert_eq!(open(cx), shown);
}

#[gpui::test]
fn the_testing_panel_lists_the_tests_runs_them_and_goes_to_them(cx: &mut TestAppContext) {
    use std::{cell::RefCell, rc::Rc};
    let folder = TestFolder::new("tests-panel", &["cards.toml"]);
    let home = folder.0.canonicalize().unwrap();
    let cards = home.join("cards.toml");
    std::fs::write(&cards, "deck\nace\nking\n").unwrap();
    let (workspace, cx) = open_workspace(cx);
    let asked: Rc<RefCell<Vec<TestRequest>>> = Rc::default();
    cx.update(|_, cx| {
        let registry = cx.default_global::<ProjectKindRegistry>();
        let marks = |name: &str| name == "cards.toml";
        registry.register("acme", "cards", marks).unwrap();
        let asked = asked.clone();
        let ask = move |request, _: &mut App| asked.borrow_mut().push(request);
        let tests = cx.default_global::<Tests>();
        tests.register("acme", vec!["cards".into()], ask).unwrap();
    });
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap();
        workspace.select_panel(&TestsPanel::ID.into(), cx);
    });
    let start = std::time::Instant::now();
    while workspace.read_with(cx, |workspace, _| workspace.test_roots().count()) == 0 {
        assert!(start.elapsed() < std::time::Duration::from_secs(10));
        std::thread::sleep(std::time::Duration::from_millis(20));
        workspace.update(cx, |workspace, cx| {
            workspace.refresh_project_roots(cx);
            workspace.sync_test_roots(cx);
        });
        cx.run_until_parked();
    }
    let panel = workspace.read_with(cx, |workspace, _| {
        let view = workspace.panel_view(TestsPanel::ID).unwrap().clone();
        view.downcast::<TestsPanel>().unwrap()
    });
    // Each row by its depth, name, whether it is open and how it stands.
    let rows = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        let short = |row: TestRow| (row.depth, row.label, row.open, row.state);
        let rows = panel.read_with(cx, |panel, cx| panel.rows(cx));
        rows.into_iter().map(short).collect::<Vec<_>>()
    };
    let row = |depth, label: &str, open, state| (depth, label.to_string(), open, state);
    let click = |selector: &'static str, cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        let bounds = cx.debug_bounds(selector).expect("the panel shows it");
        cx.simulate_click(bounds.center(), gpui::Modifiers::default());
        cx.run_until_parked();
    };
    // What the provider says, as a plugin's events do.
    let say = |cx: &mut gpui::VisualTestContext, change: &dyn Fn(&mut TestExplorer)| {
        cx.update(|_, cx| change(cx.global_mut::<Tests>().explorer_mut()));
    };
    let result = |state| TestResult::of(state);

    // The root alone until its tests are known, then the tree, open.
    let name = home.file_name().unwrap().to_string_lossy().into_owned();
    assert_eq!(rows(cx), [row(0, &name, None, None)]);
    let item = |id: &str, parent: Option<&str>, label: &str, line: Option<u32>| TestItem {
        id: id.into(),
        parent: parent.map(Into::into),
        label: label.into(),
        file: line.map(|_| cards.clone()),
        line,
    };
    let items = vec![
        item("deck", None, "Deck", None),
        item("deck::ace", Some("deck"), "Ace", Some(1)),
        item("deck::king", Some("deck"), "King", Some(2)),
        item("loose", None, "Loose", None),
    ];
    say(cx, &|tests| {
        assert!(tests.set_items("acme", &home, items.clone()))
    });
    let tree = |root, deck, ace, king| {
        vec![
            row(0, &name, Some(true), root),
            row(1, "Deck", Some(true), deck),
            row(2, "Ace", None, ace),
            row(2, "King", None, king),
            row(1, "Loose", None, None),
        ]
    };
    assert_eq!(rows(cx), tree(None, None, None, None));

    // A click on a test goes to its line; on a group that is written nowhere, or on the
    // mark of any, it closes it or opens it again.
    click("test-row-3", cx);
    let place = |cx: &mut gpui::VisualTestContext| {
        workspace.update(cx, |workspace, cx| {
            let editor = workspace.area.pane.read(cx).active_view().cloned().unwrap();
            let editor = editor.downcast::<Editor>().unwrap();
            let editor = editor.read(cx);
            let cursor = editor.buffer().offset_to_point(editor.selection().head());
            cursor.unwrap().line
        })
    };
    assert_eq!(place(cx), 2);
    click("test-row-1", cx);
    let closed = [
        row(0, &name, Some(true), None),
        row(1, "Deck", Some(false), None),
        row(1, "Loose", None, None),
    ];
    assert_eq!(rows(cx), closed);
    click("test-mark-1", cx);
    assert_eq!(rows(cx), tree(None, None, None, None));
    click("test-mark-0", cx);
    assert_eq!(rows(cx), [row(0, &name, Some(false), None)]);
    click("test-row-0", cx);

    // A single test is debugged from its row, if its provider says it debugs: a group and
    // a root are not.
    let debuggable = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        let rows = panel.read_with(cx, |panel, cx| panel.rows(cx));
        rows.iter().map(|row| row.debuggable).collect::<Vec<_>>()
    };
    assert_eq!(debuggable(cx), [false; 5]);
    assert!(cx.debug_bounds("test-debug-2").is_none());
    cx.update(|_, cx| cx.global_mut::<Tests>().set_debugs("acme"));
    assert_eq!(debuggable(cx), [false, false, true, true, true]);
    assert!(cx.debug_bounds("test-debug-1").is_none());
    // Run, then debug, and those of all the rows one under the other.
    let left = |name: &'static str, cx: &mut gpui::VisualTestContext| {
        cx.debug_bounds(name).expect("the button is drawn").left()
    };
    assert!(left("test-run-3", cx) < left("test-debug-3", cx));
    assert_eq!(left("test-run-1", cx), left("test-run-3", cx));
    let label = panel.read_with(cx, |panel, cx| panel.rows(cx)[3].label.clone());
    says_what_it_does("test-run-3", &format!("Run {label}"), cx);
    says_what_it_does("test-debug-3", &format!("Debug {label}"), cx);
    asked.borrow_mut().clear();
    click("test-debug-3", cx);
    let run = match &asked.borrow()[..] {
        [TestRequest::Debug { run, root, test }] if *root == home && test == "deck::king" => *run,
        other => panic!("asked {other:?}"),
    };
    say(cx, &|tests| assert!(tests.finish("acme", run)));
    assert_eq!(rows(cx), tree(None, None, None, None));

    // A test is run from its row; while its root has a run going, the root's button stops it.
    asked.borrow_mut().clear();
    click("test-run-2", cx);
    let run = match &asked.borrow()[..] {
        [TestRequest::Run { run, root, tests }] if *root == home && tests[..] == ["deck::ace"] => {
            *run
        }
        other => panic!("asked {other:?}"),
    };
    let (running, passed, failed) = (TestState::Running, TestState::Passed, TestState::Failed);
    say(cx, &|tests| {
        assert!(tests.report("acme", run, "deck::ace", result(running)))
    });
    let going = Some(running);
    assert_eq!(rows(cx), tree(going, going, going, None));
    assert!(cx.debug_bounds("test-running-2").is_some());
    click("test-cancel-0", cx);
    assert_eq!(asked.borrow()[1], TestRequest::Cancel(run));
    say(cx, &|tests| {
        assert!(tests.report("acme", run, "deck::ace", result(passed)));
        assert!(tests.finish("acme", run));
    });
    assert_eq!(
        rows(cx),
        tree(Some(passed), Some(passed), Some(passed), None)
    );

    // Run All runs every root whole; a group stands as the worst under it.
    asked.borrow_mut().clear();
    click("tests-run-all", cx);
    let run = match &asked.borrow()[..] {
        [TestRequest::Run { run, tests, .. }] if tests.is_empty() => *run,
        other => panic!("asked {other:?}"),
    };
    say(cx, &|tests| {
        assert!(tests.report("acme", run, "deck::ace", result(passed)));
        assert!(tests.report("acme", run, "deck::king", result(failed)));
    });
    cx.update(|_, cx| assert!(finish_test_run("acme", run, cx)));
    let after = tree(Some(failed), Some(failed), Some(passed), Some(failed));
    assert_eq!(rows(cx), after);
    // The rail has how many failed, until they are run again.
    let badge = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        cx.update(|_, cx| {
            let panels = cx.global::<SidePanelRegistry>();
            panels.get(TestsPanel::ID).unwrap().badge
        })
    };
    assert_eq!(badge(cx), Some(1));
    assert!(cx.debug_bounds("test-failed-3").is_some());
    assert!(cx.debug_bounds("test-run-0").is_some());

    // One that failed without a word has nothing to open. With one, a click on the test
    // opens it and goes to the test; a click on what it said goes to where it failed.
    assert!(cx.debug_bounds("test-said-3").is_none());
    let says = |cx: &mut gpui::VisualTestContext, state, message: &str, line| {
        let run = cx.update(|_, cx| run_tests("acme", &home, Vec::new(), cx).unwrap());
        let result = TestResult {
            message: Some(message.into()),
            file: Some(cards.clone()),
            line,
            ..result(state)
        };
        say(cx, &|tests| {
            assert!(tests.report("acme", run, "deck::ace", TestResult::of(passed)));
            assert!(tests.report("acme", run, "deck::king", result.clone()));
        });
        cx.update(|_, cx| assert!(finish_test_run("acme", run, cx)));
        let rows = panel.read_with(cx, |panel, cx| panel.rows(cx));
        assert!(rows[2].said.is_none() && rows[2].open.is_none());
        (rows[3].open, rows[3].said.clone().unwrap())
    };
    let missing = TestSaid {
        message: "The king is missing".into(),
        place: Some((cards.clone(), 0)),
    };
    let found = says(cx, failed, "\nThe king is missing\n", Some(0));
    assert_eq!(found, (Some(false), missing));
    click("test-row-3", cx);
    assert_eq!(place(cx), 2);
    click("test-said-3", cx);
    assert_eq!(place(cx), 0);
    // It stays open while it is chosen again, and the mark closes it.
    click("test-row-3", cx);
    assert_eq!(place(cx), 2);
    assert_eq!(rows(cx)[3].2, Some(true));
    click("test-mark-3", cx);
    assert_eq!(rows(cx)[3].2, Some(false));
    let (open, said) = says(cx, TestState::Skipped, "Not today", None);
    assert_eq!((open, &*said.message), (Some(false), "Not today"));
    // As it was, for what follows.
    asked.borrow_mut().clear();
    click("tests-run-all", cx);
    let run = match &asked.borrow()[..] {
        [TestRequest::Run { run, .. }] => *run,
        other => panic!("asked {other:?}"),
    };
    say(cx, &|tests| {
        assert!(tests.report("acme", run, "deck::ace", result(passed)));
        assert!(tests.report("acme", run, "deck::king", result(failed)));
    });
    cx.update(|_, cx| assert!(finish_test_run("acme", run, cx)));

    // What a run prints is in the output channel of its root, emptied when the next
    // starts, with how many tests passed, failed and were skipped as its last line; the
    // root's row says the same of its latest run.
    let channel = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, cx| {
            let channels = cx.default_global::<OutputChannels>();
            let shown = |(id, title): (&SharedString, &SharedString)| {
                (title.to_string(), channels.text(id).unwrap())
            };
            channels.iter().map(shown).collect::<Vec<_>>()
        })
    };
    let summary = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        let rows = panel.read_with(cx, |panel, cx| panel.rows(cx));
        rows.into_iter().map(|row| row.summary).collect::<Vec<_>>()
    };
    let title = format!("Tests: {name}");
    assert_eq!(
        channel(cx),
        [(
            title.clone(),
            "Tests finished: 1 passed, 1 failed.\n".into()
        )]
    );
    assert_eq!(summary(cx)[0].as_deref(), Some("1 passed, 1 failed"));
    assert!(cx.debug_bounds("test-summary-0").is_some());
    asked.borrow_mut().clear();
    click("test-run-1", cx);
    let run = match &asked.borrow()[..] {
        [TestRequest::Run { run, .. }] => *run,
        other => panic!("asked {other:?}"),
    };
    assert_eq!(channel(cx), [(title.clone(), String::new())]);
    assert_eq!(summary(cx), vec![None; 5]);
    cx.update(|_, cx| {
        assert!(test_output("acme", run, "dealing\n", cx));
        assert!(!test_output("other", run, "not its run\n", cx));
        let tests = cx.global_mut::<Tests>().explorer_mut();
        assert!(tests.report("acme", run, "deck::ace", result(passed)));
        assert!(tests.report("acme", run, "deck::king", result(TestState::Skipped)));
    });
    assert_eq!(summary(cx)[0].as_deref(), Some("1 passed, 1 skipped"));
    assert_eq!(badge(cx), None);
    cx.update(|_, cx| {
        assert!(test_output("acme", run, "dealt", cx));
        assert!(finish_test_run("acme", run, cx));
        assert!(!finish_test_run("acme", run, cx));
        assert!(!test_output("acme", run, "late\n", cx));
    });
    let printed = "dealing\ndealt\nTests finished: 1 passed, 1 skipped.\n";
    assert_eq!(channel(cx), [(title, printed.into())]);
    assert_eq!(summary(cx)[0].as_deref(), Some("1 passed, 1 skipped"));

    // Refresh asks the providers again.
    asked.borrow_mut().clear();
    click("tests-refresh", cx);
    let again = TestRequest::Discover {
        root: home.clone(),
        kind: "cards".into(),
    };
    assert_eq!(*asked.borrow(), [again]);
}

#[gpui::test]
fn the_tests_of_an_open_file_have_gutter_markers_that_run_them(cx: &mut TestAppContext) {
    use std::{cell::RefCell, rc::Rc};
    use xm_editor::{GutterPlace, MarkerIcon};
    let folder = TestFolder::new("test-markers", &["cards.toml", "other.toml"]);
    let home = folder.0.canonicalize().unwrap();
    let cards = home.join("cards.toml");
    std::fs::write(&cards, "deck\nace\nking\nqueen\n").unwrap();
    let (workspace, cx) = open_workspace(cx);
    let asked: Rc<RefCell<Vec<TestRequest>>> = Rc::default();
    cx.update(|_, cx| {
        let registry = cx.default_global::<ProjectKindRegistry>();
        let marks = |name: &str| name == "cards.toml";
        registry.register("acme", "cards", marks).unwrap();
        let asked = asked.clone();
        let ask = move |request, _: &mut App| asked.borrow_mut().push(request);
        let tests = cx.default_global::<Tests>();
        tests.register("acme", vec!["cards".into()], ask).unwrap();
    });
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap();
        workspace.open_file(&cards, window, cx);
    });
    let start = std::time::Instant::now();
    while workspace.read_with(cx, |workspace, _| workspace.test_roots().count()) == 0 {
        assert!(start.elapsed() < std::time::Duration::from_secs(10));
        std::thread::sleep(std::time::Duration::from_millis(20));
        workspace.update(cx, |workspace, cx| {
            workspace.refresh_project_roots(cx);
            workspace.sync_test_roots(cx);
        });
        cx.run_until_parked();
    }
    let editor = workspace.read_with(cx, |workspace, cx| {
        let view = workspace.area.pane.read(cx).active_view().cloned().unwrap();
        view.downcast::<Editor>().unwrap()
    });
    // The markers of the file: the line, the glyph and what each says.
    let markers = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        let document = workspace.read_with(cx, |workspace, cx| workspace.document_of(&cards, cx));
        let document = document.unwrap();
        let short = |marker: &xm_editor::GutterMarker| {
            let MarkerIcon::Glyph(glyph) = &marker.look.icon else {
                panic!("not a glyph");
            };
            let says = marker.look.tooltip.clone().unwrap();
            (marker.line, glyph.to_string(), says.to_string())
        };
        document.read_with(cx, |document, _| {
            let markers = document.gutter_markers(TEST_MARKERS);
            markers.iter().map(short).collect::<Vec<_>>()
        })
    };
    let marker = |line, glyph: &str, says: &str| (line, glyph.to_string(), says.to_string());
    let say = |cx: &mut gpui::VisualTestContext, change: &dyn Fn(&mut TestExplorer)| {
        cx.update(|_, cx| change(cx.global_mut::<Tests>().explorer_mut()));
    };
    assert_eq!(markers(cx), []);

    // A marker for each test written in the file, on its line: not for one written
    // nowhere, or in a file that is not open.
    let item = |id: &str, file: Option<&std::path::Path>, line| TestItem {
        id: id.into(),
        parent: None,
        label: id.to_uppercase(),
        file: file.map(Into::into),
        line,
    };
    let other = home.join("other.toml");
    let items = vec![
        item("ace", Some(&cards), Some(1)),
        item("king", Some(&cards), Some(2)),
        item("nowhere", None, None),
        item("elsewhere", Some(&other), Some(0)),
        item("lineless", Some(&cards), None),
    ];
    say(cx, &|tests| {
        assert!(tests.set_items("acme", &home, items.clone()))
    });
    let not_run = [
        marker(1, "\u{25b7}", "Run ACE"),
        marker(2, "\u{25b7}", "Run KING"),
    ];
    assert_eq!(markers(cx), not_run);

    // A click on a marker runs its test; how it goes shows on the marker.
    asked.borrow_mut().clear();
    let click = |line: usize, cx: &mut gpui::VisualTestContext| {
        let place = GutterPlace {
            owner: TEST_MARKERS,
            line,
        };
        editor.update(cx, |_, cx| cx.emit(EditorEvent::GutterClicked(place)));
        cx.run_until_parked();
    };
    click(0, cx);
    assert!(asked.borrow().is_empty());
    click(2, cx);
    let run = match &asked.borrow()[..] {
        [TestRequest::Run { run, root, tests }] if *root == home && tests[..] == ["king"] => *run,
        other => panic!("asked {other:?}"),
    };
    let report = |state, message: Option<&str>| {
        let result = TestResult {
            message: message.map(Into::into),
            ..TestResult::of(state)
        };
        move |tests: &mut TestExplorer| assert!(tests.report("acme", run, "king", result.clone()))
    };
    say(cx, &report(TestState::Running, None));
    assert_eq!(markers(cx)[1], marker(2, "\u{25d4}", "KING is running"));

    // The text changes: the markers go with their lines, and a click still runs the
    // right test; what a failed test said is on its marker.
    let document = workspace.read_with(cx, |workspace, cx| workspace.document_of(&cards, cx));
    let edit = [(0..0, "\n")];
    assert!(
        document
            .unwrap()
            .update(cx, |document, cx| document.replace(&edit, cx))
    );
    say(cx, &report(TestState::Failed, Some("The king is missing")));
    let failed = [
        marker(2, "\u{25b7}", "Run ACE"),
        marker(3, "\u{2717}", "KING failed: The king is missing"),
    ];
    assert_eq!(markers(cx), failed);
    say(cx, &|tests| assert!(tests.finish("acme", run)));
    asked.borrow_mut().clear();
    click(2, cx);
    assert!(matches!(
        &asked.borrow()[..],
        [TestRequest::Run { tests, .. }] if tests[..] == ["ace"]
    ));

    // Found again, the tests are where the provider says; with no tests, no markers.
    let moved = vec![item("ace", Some(&cards), Some(3))];
    say(cx, &|tests| {
        assert!(tests.set_items("acme", &home, moved.clone()))
    });
    assert_eq!(markers(cx), [marker(3, "\u{25b7}", "Run ACE")]);
    say(cx, &|tests| {
        assert!(tests.set_items("acme", &home, Vec::new()))
    });
    assert_eq!(markers(cx), []);
}

#[gpui::test]
fn what_can_be_run_in_the_project_roots_is_asked_of_its_providers_and_kept(
    cx: &mut TestAppContext,
) {
    use std::{cell::RefCell, rc::Rc};
    let files = [
        "cards.toml",
        "box/cards.toml",
        "Cargo.toml",
        "docs/readme.md",
    ];
    let folder = TestFolder::new("run-roots", &files);
    // As the workspace names it: the system's temporary folder is behind a link.
    let home = folder.0.canonicalize().unwrap();
    let (workspace, cx) = open_workspace(cx);
    let asked: Rc<RefCell<Vec<RunDiscovery>>> = Rc::default();
    cx.update(|_, cx| {
        let registry = cx.default_global::<ProjectKindRegistry>();
        let cards = |name: &str| name == "cards.toml";
        registry.register("acme", "cards", cards).unwrap();
        let cargo = |name: &str| name == "Cargo.toml";
        registry.register("acme", "cargo", cargo).unwrap();
        // The provider for one of its kinds, once.
        let all = cx.default_global::<RunConfigurations>();
        let asked = asked.clone();
        let ask = move |request, _: &mut App| asked.borrow_mut().push(request);
        all.register("acme", vec!["cards".into()], ask).unwrap();
        assert!(all.register("acme", Vec::new(), |_, _| {}).is_err());
    });
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap();
    });
    let roots = |cx: &mut gpui::VisualTestContext| -> Vec<std::path::PathBuf> {
        workspace.read_with(cx, |workspace, _| {
            let roots = workspace.run_roots();
            roots.map(|(_, root)| root.to_path_buf()).collect()
        })
    };
    // What was asked since the last time, without repeats, once what the workspace does
    // every `WATCH_INTERVAL` has made `done` true.
    let settle = |cx: &mut gpui::VisualTestContext,
                  done: &dyn Fn(&[RunDiscovery], usize) -> bool| {
        let start = std::time::Instant::now();
        loop {
            workspace.update(cx, |workspace, cx| {
                workspace.refresh_project_roots(cx);
                workspace.sync_run_roots(cx);
            });
            cx.run_until_parked();
            let mut requests = asked.borrow().clone();
            requests.dedup();
            let known = roots(cx).len();
            if done(&requests, known) {
                asked.borrow_mut().clear();
                return requests;
            }
            assert!(
                start.elapsed().as_secs() < 10,
                "asked {requests:?}, {known} roots"
            );
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    };
    let discover = |path: &str| RunDiscovery {
        root: match path {
            "" => home.clone(),
            path => home.join(path),
        },
        kind: "cards".into(),
    };
    let both = [discover(""), discover("box")];

    // The provider is asked for each root of its kind, not for a root of another kind;
    // again on request, and when the files of the folder change.
    let first = settle(cx, &|asked, roots| asked.len() >= 2 && roots == 2);
    assert_eq!(first[..2], both);
    assert_eq!(roots(cx), [home.clone(), home.join("box")]);
    workspace.update(cx, |workspace, cx| workspace.refresh_run_configurations(cx));
    assert_eq!(settle(cx, &|asked, _| !asked.is_empty())[..2], both);
    std::fs::write(home.join("box/more.toml"), "").unwrap();
    assert_eq!(settle(cx, &|asked, _| !asked.is_empty())[..2], both);
    // Also one that another program writes into.
    std::thread::sleep(std::time::Duration::from_millis(1000));
    settle(cx, &|_, _| true);
    std::fs::write(home.join("docs/readme.md"), "more").unwrap();
    assert_eq!(settle(cx, &|asked, _| !asked.is_empty())[..2], both);

    // What it says is kept for the root, whole, without a repeated id; not for a root
    // that is not its own.
    let boxed = home.join("box");
    let configuration = |id: &str, program: &str| RunConfiguration {
        id: id.into(),
        label: id.to_uppercase(),
        program: program.into(),
        args: vec!["--fast".into()],
        cwd: None,
        env: vec![("DECK".into(), "full".into())],
        debug: None,
    };
    let ids = |cx: &mut gpui::VisualTestContext, root: &std::path::Path| {
        cx.update(|_, cx| {
            let all = cx.global::<RunConfigurations>().of("acme", root)?;
            let short = |it: &RunConfiguration| format!("{} {}", it.id, it.program);
            Some(all.iter().map(short).collect::<Vec<_>>())
        })
    };
    assert_eq!(ids(cx, &boxed), Some(Vec::new()));
    assert_eq!(ids(cx, &home.join("docs")), None);
    cx.update(|_, cx| {
        let all = cx.global_mut::<RunConfigurations>();
        let said = vec![
            configuration("deal", "deal"),
            configuration("shuffle", "shuffle"),
            configuration("deal", "again"),
        ];
        assert!(all.set("acme", &boxed, said));
        assert!(!all.set("acme", &home.join("docs"), vec![configuration("x", "x")]));
        assert!(!all.set("other", &boxed, vec![configuration("x", "x")]));
    });
    let kept = vec!["deal deal".to_string(), "shuffle shuffle".to_string()];
    assert_eq!(ids(cx, &boxed), Some(kept));
    cx.update(|_, cx| {
        let all = cx.global_mut::<RunConfigurations>();
        assert!(all.set("acme", &boxed, vec![configuration("draw", "draw")]));
    });
    assert_eq!(ids(cx, &boxed), Some(vec!["draw draw".to_string()]));

    // A root that is no longer one is forgotten, and all of them with the folder.
    std::fs::remove_file(boxed.join("cards.toml")).unwrap();
    settle(cx, &|_, roots| roots == 1);
    assert_eq!((ids(cx, &boxed), ids(cx, &home)), (None, Some(Vec::new())));
    workspace.update_in(cx, |workspace, window, cx| {
        workspace
            .open_folder(home.join("docs"), window, cx)
            .unwrap();
    });
    assert!(roots(cx).is_empty());
    assert_eq!(ids(cx, &home), None);
}

#[cfg(unix)]
#[gpui::test]
fn run_configurations_are_started_stopped_and_restarted_each_with_its_channel(
    cx: &mut TestAppContext,
) {
    let folder = TestFolder::new("running", &["cards.toml", "tools/readme.md"]);
    let home = folder.0.canonicalize().unwrap();
    let (workspace, cx) = open_workspace(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap();
    });
    // What a provider said can be run in the folder.
    let shell = |id: &str, script: &str, cwd: Option<&str>| RunConfiguration {
        id: id.into(),
        label: id.to_uppercase(),
        program: "sh".into(),
        args: vec!["-c".into(), script.into()],
        cwd: cwd.map(|cwd| home.join(cwd)),
        env: vec![("DECK".into(), "full".into())],
        debug: None,
    };
    let missing = RunConfiguration {
        program: "xm-no-such-program".into(),
        args: Vec::new(),
        ..shell("missing", "", None)
    };
    cx.update(|_, cx| {
        let all = cx.default_global::<RunConfigurations>();
        all.add_root("acme", &home);
        let said = vec![
            shell(
                "deal",
                "echo $DECK deck in $(basename $PWD); printf done; exit 3",
                Some("tools"),
            ),
            shell("serve", "echo serving; sleep 600", None),
            shell("wait", "echo waiting; sleep 600", None),
            missing,
        ];
        assert!(all.set("acme", &home, said));
    });
    let start = |id: &str, cx: &mut gpui::VisualTestContext| {
        workspace.update(cx, |workspace, cx| {
            workspace.start_run("acme", &home, id, cx)
        })
    };
    let status = |id: &str, cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, _| {
            workspace.run_status("acme", &home, id).cloned()
        })
    };
    // What the channel of a run says, by its title.
    let printed = |title: &str, cx: &mut gpui::VisualTestContext| {
        cx.update(|_, cx| {
            let channels = cx.default_global::<OutputChannels>();
            let mut all = channels.iter();
            let id = all
                .find(|(_, its)| its.as_ref() == title)
                .map(|(id, _)| id.clone())?;
            channels.text(&id)
        })
    };
    let wait = |done: &dyn Fn(&mut gpui::VisualTestContext) -> bool,
                cx: &mut gpui::VisualTestContext| {
        let start = std::time::Instant::now();
        while !done(cx) {
            assert!(start.elapsed() < std::time::Duration::from_secs(20));
            std::thread::sleep(std::time::Duration::from_millis(20));
            cx.run_until_parked();
        }
    };

    // Nothing runs what is not a configuration of the root.
    assert!(!start("nothing", cx));
    assert_eq!(status("deal", cx), None);

    // A program runs in its folder with its environment; what it prints is in its
    // channel, after the command and before how it ended.
    assert!(start("deal", cx));
    wait(
        &|cx| status("deal", cx) == Some(RunStatus::Exited(Some(3))),
        cx,
    );
    let said = "> sh -c echo $DECK deck in $(basename $PWD); printf done; exit 3\n\
                full deck in tools\ndone\nExited with code 3.\n";
    assert_eq!(printed("Run: DEAL", cx).as_deref(), Some(said));

    // Several run at once, each once; one is stopped without the other.
    assert!(start("serve", cx) && start("wait", cx));
    assert!(!start("serve", cx));
    wait(
        &|cx| printed("Run: SERVE", cx).is_some_and(|text| text.contains("serving\n")),
        cx,
    );
    wait(
        &|cx| printed("Run: WAIT", cx).is_some_and(|text| text.contains("waiting\n")),
        cx,
    );
    let stop = |id: &str, cx: &mut gpui::VisualTestContext| {
        workspace.update(cx, |workspace, _| workspace.stop_run("acme", &home, id))
    };
    assert!(stop("serve", cx));
    wait(&|cx| status("serve", cx) == Some(RunStatus::Stopped), cx);
    assert!(
        printed("Run: SERVE", cx)
            .unwrap()
            .ends_with("serving\nStopped.\n")
    );
    assert!(!stop("serve", cx) && !stop("deal", cx));
    assert_eq!(status("wait", cx), Some(RunStatus::Running));

    // Restarted, a run that is going is ended and started anew, and one that is over
    // just started: the channel has the new run only.
    let restart = |id: &str, cx: &mut gpui::VisualTestContext| {
        workspace.update(cx, |workspace, cx| {
            workspace.restart_run("acme", &home, id, cx)
        })
    };
    assert!(restart("wait", cx));
    assert_eq!(status("wait", cx), Some(RunStatus::Running));
    wait(
        &|cx| printed("Run: WAIT", cx).is_some_and(|text| text.contains("waiting\n")),
        cx,
    );
    assert_eq!(
        printed("Run: WAIT", cx)
            .unwrap()
            .matches("\nwaiting\n")
            .count(),
        1
    );
    assert!(restart("deal", cx));
    wait(
        &|cx| status("deal", cx) == Some(RunStatus::Exited(Some(3))),
        cx,
    );
    assert_eq!(printed("Run: DEAL", cx).as_deref(), Some(said));

    // A program that cannot be started says why.
    assert!(start("missing", cx));
    assert!(matches!(status("missing", cx), Some(RunStatus::Failed(_))));
    let failed = printed("Run: MISSING", cx).unwrap();
    assert!(
        failed.starts_with("> xm-no-such-program\nCould not start it: "),
        "{failed}"
    );
    let runs = workspace.read_with(cx, |workspace, _| {
        let short = |run: &RunState| (run.id.clone(), run.label.clone());
        workspace.runs().map(short).collect::<Vec<_>>()
    });
    let pair = |id: &str| (id.to_string(), id.to_uppercase());
    assert_eq!(
        runs,
        [pair("serve"), pair("wait"), pair("deal"), pair("missing")]
    );

    // With the folder, what runs is stopped and its channels go.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace
            .open_folder(home.join("tools"), window, cx)
            .unwrap();
        assert_eq!(workspace.runs().count(), 0);
    });
    assert_eq!(printed("Run: WAIT", cx), None);
}

#[cfg(unix)]
#[gpui::test]
fn the_debug_panel_lists_what_can_be_run_by_root_and_runs_it(cx: &mut TestAppContext) {
    let folder = TestFolder::new(
        "run-panel",
        &["cards.toml", "box/cards.toml", "empty/cards.toml"],
    );
    let home = folder.0.canonicalize().unwrap();
    let (workspace, cx) = open_workspace(cx);
    cx.update(|_, cx| {
        let registry = cx.default_global::<ProjectKindRegistry>();
        let cards = |name: &str| name == "cards.toml";
        registry.register("acme", "cards", cards).unwrap();
        let all = cx.default_global::<RunConfigurations>();
        all.register("acme", vec!["cards".into()], |_, _| {})
            .unwrap();
    });
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap();
        workspace.select_panel(&DebugPanel::ID.into(), cx);
    });
    let panel = workspace.read_with(cx, |workspace, _| {
        let view = workspace.panel_view(DebugPanel::ID).unwrap().clone();
        view.downcast::<DebugPanel>().unwrap()
    });
    // A row as "label status", a root as "[name]".
    let rows = |cx: &mut gpui::VisualTestContext| -> Vec<String> {
        cx.run_until_parked();
        let rows = panel.read_with(cx, |panel, cx| panel.run_rows(cx));
        let short = |row: &RunRow| match row {
            RunRow::Root { name } => format!("[{name}]"),
            RunRow::Configuration { label, status, .. } => match status {
                None => label.clone(),
                Some(status) => format!("{label} {status:?}"),
            },
        };
        rows.iter().map(short).collect()
    };
    let wait = |done: &dyn Fn(&mut gpui::VisualTestContext) -> bool,
                cx: &mut gpui::VisualTestContext| {
        let start = std::time::Instant::now();
        while !done(cx) {
            assert!(
                start.elapsed() < std::time::Duration::from_secs(20),
                "{:?}",
                rows(cx)
            );
            workspace.update(cx, |workspace, cx| {
                workspace.refresh_project_roots(cx);
                workspace.sync_run_roots(cx);
            });
            cx.run_until_parked();
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    };
    let click = |selector: &'static str, cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        let bounds = cx.debug_bounds(selector).expect("the panel shows it");
        cx.simulate_click(bounds.center(), gpui::Modifiers::default());
        cx.run_until_parked();
    };

    // Nothing to run: no section. Then what the provider says, by root, in its order;
    // a root with nothing to run is left out.
    wait(
        &|cx| workspace.read_with(cx, |workspace, _| workspace.run_roots().count() == 3),
        cx,
    );
    assert!(rows(cx).is_empty());
    assert!(cx.debug_bounds("run-refresh").is_none());
    let shell = |id: &str, script: &str| RunConfiguration {
        id: id.into(),
        label: id.to_uppercase(),
        program: "sh".into(),
        args: vec!["-c".into(), script.into()],
        cwd: None,
        env: Vec::new(),
        debug: None,
    };
    cx.update(|_, cx| {
        let all = cx.global_mut::<RunConfigurations>();
        let said = vec![shell("serve", "sleep 600"), shell("deal", "exit 3")];
        assert!(all.set("acme", &home, said));
        assert!(all.set("acme", &home.join("box"), vec![shell("pack", "exit 0")]));
    });
    let name = home.file_name().unwrap().to_string_lossy().into_owned();
    let listed = [
        format!("[{name}]"),
        "SERVE".into(),
        "DEAL".into(),
        "[box]".into(),
        "PACK".into(),
    ];
    assert_eq!(rows(cx), listed);
    assert!(cx.debug_bounds("run-refresh").is_some());

    // Each is run from its row, which then says how it stands; while it runs it can
    // be stopped or started again instead.
    assert!(cx.debug_bounds("run-stop-1").is_none());
    click("run-start-1", cx);
    click("run-start-2", cx);
    click("run-start-4", cx);
    assert_eq!(rows(cx)[1], "SERVE Running");
    wait(
        &|cx| rows(cx)[2] == "DEAL Exited(Some(3))" && rows(cx)[4] == "PACK Exited(Some(0))",
        cx,
    );
    assert!(cx.debug_bounds("run-start-2").is_some());
    click("run-restart-1", cx);
    assert_eq!(rows(cx)[1], "SERVE Running");
    click("run-stop-1", cx);
    wait(&|cx| rows(cx)[1] == "SERVE Stopped", cx);
    assert!(cx.debug_bounds("run-start-1").is_some());

    // What still runs stays listed when the provider no longer says it.
    click("run-start-1", cx);
    cx.update(|_, cx| {
        let all = cx.global_mut::<RunConfigurations>();
        assert!(all.set("acme", &home, vec![shell("deal", "exit 3")]));
    });
    assert_eq!(
        rows(cx)[..3],
        [
            format!("[{name}]"),
            "DEAL Exited(Some(3))".into(),
            "SERVE Running".into()
        ]
    );
    click("run-stop-2", cx);
    wait(&|cx| rows(cx).len() == 4, cx);
    assert_eq!(
        rows(cx)[1..],
        ["DEAL Exited(Some(3))", "[box]", "PACK Exited(Some(0))"]
    );
}

#[cfg(unix)]
#[gpui::test]
fn run_last_starts_again_what_was_started_last_and_stop_ends_what_runs(cx: &mut TestAppContext) {
    let folder = TestFolder::new("run-last", &["cards.toml"]);
    let home = folder.0.canonicalize().unwrap();
    let (workspace, cx) = open_workspace(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap();
    });
    let shell = |id: &str, script: &str| RunConfiguration {
        id: id.into(),
        label: id.to_uppercase(),
        program: "sh".into(),
        args: vec!["-c".into(), script.into()],
        cwd: None,
        env: Vec::new(),
        debug: None,
    };
    let both = vec![shell("serve", "sleep 600"), shell("wait", "sleep 600")];
    cx.update(|_, cx| {
        let all = cx.default_global::<RunConfigurations>();
        all.add_root("acme", &home);
        assert!(all.set("acme", &home, both.clone()));
    });
    // The runs in the order they were started, as "id status".
    let runs = |cx: &mut gpui::VisualTestContext| -> Vec<String> {
        cx.run_until_parked();
        workspace.read_with(cx, |workspace, _| {
            let short = |run: &RunState| format!("{} {:?}", run.id, run.status);
            workspace.runs().map(short).collect()
        })
    };
    let wait = |expected: &[&str], cx: &mut gpui::VisualTestContext| {
        let start = std::time::Instant::now();
        while runs(cx) != expected {
            assert!(
                start.elapsed() < std::time::Duration::from_secs(20),
                "{:?}",
                runs(cx)
            );
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    };

    // Nothing was run yet: the commands do nothing.
    cx.simulate_keystrokes("ctrl-f5 ctrl-shift-f5");
    assert!(runs(cx).is_empty());

    // Stop ends what was started last of what runs, one at a time.
    let start = |id: &str, cx: &mut gpui::VisualTestContext| {
        workspace.update(cx, |workspace, cx| {
            workspace.start_run("acme", &home, id, cx)
        })
    };
    assert!(start("serve", cx) && start("wait", cx));
    cx.simulate_keystrokes("ctrl-shift-f5");
    wait(&["serve Running", "wait Stopped"], cx);
    cx.simulate_keystrokes("ctrl-shift-f5");
    wait(&["serve Stopped", "wait Stopped"], cx);
    cx.simulate_keystrokes("ctrl-shift-f5");
    assert_eq!(runs(cx), ["serve Stopped", "wait Stopped"]);

    // Run Last starts the last again, also while it runs; the commands do the same.
    cx.simulate_keystrokes("ctrl-f5");
    assert_eq!(runs(cx), ["serve Stopped", "wait Running"]);
    assert!(start("serve", cx));
    cx.dispatch_action(RunLast);
    assert_eq!(runs(cx), ["wait Running", "serve Running"]);
    let channel = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, cx| {
            let channels = cx.default_global::<OutputChannels>();
            let mut all = channels.iter();
            let id = all.find(|(_, title)| title.as_ref() == "Run: SERVE");
            let id = id.map(|(id, _)| id.clone()).unwrap();
            channels.text(&id).unwrap()
        })
    };
    assert_eq!(channel(cx), "> sh -c sleep 600\n");
    cx.dispatch_action(StopRun);
    wait(&["wait Running", "serve Stopped"], cx);

    // What can no longer be run is not started again.
    cx.update(|_, cx| {
        let all = cx.global_mut::<RunConfigurations>();
        assert!(all.set("acme", &home, Vec::new()));
    });
    cx.simulate_keystrokes("ctrl-f5");
    assert_eq!(runs(cx), ["wait Running", "serve Stopped"]);
}

#[cfg(unix)]
#[gpui::test]
fn the_users_run_configurations_are_read_from_the_project_listed_and_run(cx: &mut TestAppContext) {
    // The file as the user writes it.
    let said = parse_user_runs(
        r#"
            [[run]]
            name = "Serve"
            program = "bin/serve"
            args = ["--port", "8080"]
            cwd = "server"
            env = { PORT = "8080", HOST = "localhost" }

            [run.debug]
            debugger = "lldb"
            request = "attach"
            arguments = { program = "${root}/bin/serve", ports = [8080], wait = true }
            build = { program = "make", args = ["serve"], cwd = "server" }

            [[run]]
            name = "Check"
            program = "true"
        "#,
        std::path::Path::new("/home"),
    );
    let serve = RunConfiguration {
        id: "Serve".into(),
        label: "Serve".into(),
        program: "bin/serve".into(),
        args: vec!["--port".into(), "8080".into()],
        cwd: Some("/home/server".into()),
        env: vec![
            ("HOST".into(), "localhost".into()),
            ("PORT".into(), "8080".into()),
        ],
        debug: Some(RunDebug {
            debugger: "lldb".into(),
            start: DebugStart::Attach,
            arguments: serde_json::json!({
                "program": "/home/bin/serve", "ports": [8080], "wait": true,
            }),
            build: Some(BuildStep {
                program: "make".into(),
                args: vec!["serve".into()],
                cwd: Some("/home/server".into()),
                env: Vec::new(),
            }),
        }),
    };
    let said = said.unwrap();
    assert_eq!(
        (said.len(), &said[0], said[1].cwd.as_ref()),
        (2, &serve, None)
    );
    let wrong = |text: &str| parse_user_runs(text, std::path::Path::new("/home")).unwrap_err();
    assert_eq!(
        parse_user_runs("", std::path::Path::new("/home")),
        Ok(Vec::new())
    );
    assert!(wrong("[[run]]\nname = \"x\"").contains("program"));
    assert!(wrong("[[run]]\nname = \"x\"\nprogram = \"y\"\nshell = true").contains("shell"));
    let empty = "[[run]]\nname = \"x\"\nprogram = \"y\"\n[[run]]\nname = \" \"\nprogram = \"y\"";
    assert_eq!(wrong(empty), "run 2: 'name' must not be empty");
    let debugged =
        |debug: &str| format!("[[run]]\nname = \"x\"\nprogram = \"y\"\n[run.debug]\n{debug}");
    assert!(wrong(&debugged("request = \"attach\"")).contains("debugger"));
    assert_eq!(
        wrong(&debugged("debugger = \" \"")),
        "run 1: 'debugger' must not be empty"
    );
    let built = |build: &str| debugged(&format!("debugger = \"d\"\nbuild = {build}"));
    assert_eq!(
        wrong(&built("{ program = \"\" }")),
        "run 1: the 'program' of 'build' must not be empty"
    );
    assert!(wrong(&built("{ program = \"make\", shell = true }")).contains("shell"));
    let dated = debugged("debugger = \"d\"\narguments = { since = 1979-05-27 }");
    assert_eq!(wrong(&dated), "run 1: a date cannot be an argument");
    assert!(wrong(&debugged("debugger = \"d\"\nrequest = \"run\"")).contains("attach"));
    let compounds = "[[compound]]\nname = \"All\"\n\
                     runs = [\"Serve\", { name = \"Deal\", root = \"app\" }]\n";
    let (runs, said) = parse_user_file(compounds, std::path::Path::new("/home")).unwrap();
    let member = |root: &str, name: &str| CompoundMember {
        root: root.into(),
        name: name.into(),
    };
    let all = RunCompound {
        name: "All".into(),
        members: vec![member("/home", "Serve"), member("/home/app", "Deal")],
    };
    assert_eq!((runs, said), (Vec::new(), vec![all]));
    assert_eq!(
        wrong("[[compound]]\nname = \"x\"\nruns = []"),
        "compound 1: 'runs' must not be empty"
    );
    assert_eq!(
        wrong(&format!("{compounds}{compounds}")),
        "compound 2: its name is taken"
    );

    // A project with the file, and a plugin's configuration in the same folder.
    let folder = TestFolder::new("user-runs", &["cards.toml", "tools/readme.md"]);
    let home = folder.0.canonicalize().unwrap();
    let file = home.join(USER_RUN_FILE);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let text = "[[run]]\nname = \"Where\"\nprogram = \"sh\"\n\
                args = [\"-c\", \"echo $WHO in $(basename $PWD)\"]\n\
                cwd = \"tools\"\nenv = { WHO = \"me\" }\n";
    std::fs::write(&file, text).unwrap();
    let (workspace, cx) = open_workspace(cx);
    cx.update(|_, cx| {
        let registry = cx.default_global::<ProjectKindRegistry>();
        let cards = |name: &str| name == "cards.toml";
        registry.register("acme", "cards", cards).unwrap();
        let all = cx.default_global::<RunConfigurations>();
        all.register("acme", vec!["cards".into()], |_, _| {})
            .unwrap();
    });
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap();
        workspace.select_panel(&DebugPanel::ID.into(), cx);
    });
    let panel = workspace.read_with(cx, |workspace, _| {
        let view = workspace.panel_view(DebugPanel::ID).unwrap().clone();
        view.downcast::<DebugPanel>().unwrap()
    });
    let rows = |cx: &mut gpui::VisualTestContext| -> Vec<String> {
        cx.run_until_parked();
        let rows = panel.read_with(cx, |panel, cx| panel.run_rows(cx));
        let short = |row: &RunRow| match row {
            RunRow::Root { .. } => "[root]".to_string(),
            RunRow::Configuration { label, status, .. } => match status {
                None => label.clone(),
                Some(status) => format!("{label} {status:?}"),
            },
        };
        rows.iter().map(short).collect()
    };
    let wait = |expected: &[&str], cx: &mut gpui::VisualTestContext| {
        let start = std::time::Instant::now();
        while rows(cx) != expected {
            assert!(
                start.elapsed() < std::time::Duration::from_secs(20),
                "{:?}",
                rows(cx)
            );
            workspace.update(cx, |workspace, cx| {
                workspace.refresh_project_roots(cx);
                workspace.sync_run_roots(cx);
            });
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    };
    let notified = |cx: &mut gpui::VisualTestContext| -> Vec<String> {
        cx.update(|_, cx| {
            let center = NotificationCenter::global(cx);
            let texts = center.read(cx).shown().map(|(_, it)| it.text.to_string());
            texts.collect()
        })
    };

    // The user's are listed in the folder, after the plugin's, and run like them.
    wait(&["[root]", "Where"], cx);
    let start = std::time::Instant::now();
    while workspace.read_with(cx, |workspace, _| workspace.run_roots().count()) < 2 {
        assert!(start.elapsed() < std::time::Duration::from_secs(20));
        workspace.update(cx, |workspace, cx| {
            workspace.refresh_project_roots(cx);
            workspace.sync_run_roots(cx);
        });
        std::thread::sleep(std::time::Duration::from_millis(20));
        cx.run_until_parked();
    }
    cx.update(|_, cx| {
        let all = cx.global_mut::<RunConfigurations>();
        let deal = RunConfiguration {
            id: "deal".into(),
            label: "Deal".into(),
            program: "true".into(),
            args: Vec::new(),
            cwd: None,
            env: Vec::new(),
            debug: None,
        };
        assert!(all.set("acme", &home, vec![deal]));
    });
    assert_eq!(rows(cx), ["[root]", "Deal", "Where"]);
    let bounds = cx.debug_bounds("run-start-2").expect("the panel shows it");
    cx.simulate_click(bounds.center(), gpui::Modifiers::default());
    wait(&["[root]", "Deal", "Where Exited(Some(0))"], cx);
    let printed = cx.update(|_, cx| {
        let channels = cx.default_global::<OutputChannels>();
        let mut all = channels.iter();
        let id = all.find(|(_, title)| title.as_ref() == "Run: Where");
        let id = id.map(|(id, _)| id.clone()).unwrap();
        channels.text(&id).unwrap()
    });
    assert!(
        printed.ends_with("\nme in tools\nExited with code 0.\n"),
        "{printed}"
    );

    // The file changes: what it says now is listed. Wrong, the user is told once and
    // what was listed stays; gone, so are its configurations.
    let refresh = |cx: &mut gpui::VisualTestContext| {
        workspace.update(cx, |workspace, cx| workspace.refresh_run_configurations(cx));
    };
    std::fs::write(
        &file,
        format!("{text}[[run]]\nname = \"More\"\nprogram = \"true\"\n"),
    )
    .unwrap();
    refresh(cx);
    assert_eq!(
        rows(cx),
        ["[root]", "Deal", "Where Exited(Some(0))", "More"]
    );
    assert!(notified(cx).is_empty());
    std::fs::write(&file, "[[run]]\nname = \"Broken\"\n").unwrap();
    refresh(cx);
    refresh(cx);
    assert_eq!(
        rows(cx),
        ["[root]", "Deal", "Where Exited(Some(0))", "More"]
    );
    let told = notified(cx);
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(
        told[0].starts_with(".xmide/run.toml cannot be read: "),
        "{told:?}"
    );
    std::fs::remove_file(&file).unwrap();
    refresh(cx);
    assert_eq!(rows(cx), ["[root]", "Deal"]);
}

#[gpui::test]
fn a_run_configuration_is_debugged_from_its_row_in_its_root(cx: &mut TestAppContext) {
    let folder = TestFolder::new("debug-run", &["app/cards.toml", "app/a.card"]);
    let real = folder.0.canonicalize().unwrap();
    let app = real.join("app");
    let file = real.join(USER_RUN_FILE);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let text = "[[run]]\nname = \"Plain\"\nprogram = \"true\"\n\
                [[run]]\nname = \"Lost\"\nprogram = \"true\"\n\
                [run.debug]\ndebugger = \"nobody\"\n";
    std::fs::write(&file, text).unwrap();
    let started = real.join("started.json");
    let record = format!("--record-start={}", started.display());
    let (workspace, cx) = open_workspace(cx);
    cx.update(|_, cx| {
        let kinds = cx.default_global::<ProjectKindRegistry>();
        let cards = |name: &str| name == "cards.toml";
        kinds.register("cards", "deck", cards).unwrap();
        let all = cx.default_global::<RunConfigurations>();
        all.register("cards", vec!["deck".into()], |_, _| {})
            .unwrap();
        let debugger = DeclaredDebugger {
            owner: "cards".into(),
            owner_name: "Cards".into(),
            id: "card-debug".into(),
            languages: vec!["card".into()],
            program: fake_debug_adapter().to_string_lossy().into_owned(),
            args: vec![record],
            configurations: vec![DeclaredDebugConfiguration {
                name: "Debug card".into(),
                start: DebugStart::Launch,
                arguments: std::rc::Rc::new(|_| serde_json::Value::Null),
            }],
            // What its adapter calls what a program is started with.
            launch: DebugLaunchFields {
                program: Some("program".into()),
                args: Some("argv".into()),
                cwd: Some("folder".into()),
                env: Some("environment".into()),
                env_as_list: true,
            },
        };
        cx.default_global::<DebuggerRegistry>().register(debugger);
    });
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&real, window, cx).unwrap();
        workspace.select_panel(&DebugPanel::ID.into(), cx);
    });
    let panel = workspace.read_with(cx, |workspace, _| {
        let view = workspace.panel_view(DebugPanel::ID).unwrap().clone();
        view.downcast::<DebugPanel>().unwrap()
    });
    // Waits for the roots to be found, and for the adapters, real processes, until `done`.
    let wait = |done: &dyn Fn(&mut gpui::VisualTestContext) -> bool,
                cx: &mut gpui::VisualTestContext| {
        let start = std::time::Instant::now();
        while !done(cx) {
            assert!(start.elapsed() < std::time::Duration::from_secs(20));
            workspace.update(cx, |workspace, cx| {
                workspace.refresh_project_roots(cx);
                workspace.sync_run_roots(cx);
            });
            std::thread::sleep(std::time::Duration::from_millis(20));
            cx.run_until_parked();
        }
    };
    wait(
        &|cx| workspace.read_with(cx, |workspace, _| workspace.run_roots().count()) == 2,
        cx,
    );
    cx.update(|_, cx| {
        let deal = RunConfiguration {
            id: "deal".into(),
            label: "Deal".into(),
            program: "true".into(),
            args: vec!["--fast".into()],
            cwd: Some("table".into()),
            env: vec![("SUIT".into(), "hearts".into())],
            debug: Some(RunDebug {
                debugger: "card-debug".into(),
                start: DebugStart::Launch,
                arguments: serde_json::json!({"program": "deal"}),
                build: None,
            }),
        };
        let all = cx.global_mut::<RunConfigurations>();
        assert!(all.set("cards", &app, vec![deal]));
    });
    cx.run_until_parked();

    // Only what says how it is debugged has Debug next to Run.
    let rows = panel.read_with(cx, |panel, cx| panel.run_rows(cx));
    let short = |row: &RunRow| match row {
        RunRow::Root { name } => format!("[{name}]"),
        RunRow::Configuration {
            label, debuggable, ..
        } => format!("{label} {debuggable}"),
    };
    let rows: Vec<String> = rows.iter().map(short).collect();
    let home = real.file_name().unwrap().to_string_lossy();
    let expected = [
        "[app]",
        "Deal true",
        &format!("[{home}]"),
        "Plain false",
        "Lost true",
    ];
    assert_eq!(rows, expected);
    assert!(cx.debug_bounds("run-debug-3").is_none());
    let left = |name: &'static str, cx: &mut gpui::VisualTestContext| {
        cx.debug_bounds(name).expect("the button is drawn").left()
    };
    assert!(left("run-start-1", cx) < left("run-debug-1", cx));
    assert_eq!(left("run-start-1", cx), left("run-start-3", cx));
    says_what_it_does("run-start-1", "Run Deal", cx);
    says_what_it_does("run-debug-1", "Debug Deal", cx);
    let debug = |index: usize, cx: &mut gpui::VisualTestContext| {
        let bounds = cx.debug_bounds(format!("run-debug-{index}").leak());
        cx.simulate_click(bounds.unwrap().center(), gpui::Modifiers::default());
        cx.run_until_parked();
    };
    let notified = |cx: &mut gpui::VisualTestContext| -> Vec<String> {
        cx.update(|_, cx| {
            let center = NotificationCenter::global(cx);
            let texts = center.read(cx).shown().map(|(_, it)| it.text.to_string());
            texts.collect()
        })
    };

    // Debug starts the debugger it names, in the configuration's root: the adapter says
    // the folder it runs in.
    debug(1, cx);
    let printed = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, cx| {
            let channels = cx.default_global::<OutputChannels>();
            let mut all = channels.iter();
            let id = all.find(|(_, title)| title.as_ref() == "Debug: Deal");
            let id = id.map(|(id, _)| id.clone());
            id.and_then(|id| channels.text(&id)).unwrap_or_default()
        })
    };
    wait(&|cx| printed(cx).contains(&*app.to_string_lossy()), cx);
    let sessions = workspace.read_with(cx, |workspace, _| workspace.debug_sessions());
    let [session] = &sessions[..] else {
        panic!("not one session: {sessions:?}");
    };
    assert_eq!(
        (
            &*session.owner,
            &*session.debugger,
            session.configuration.as_ref()
        ),
        ("cards", "card-debug", "Deal")
    );
    assert!(notified(cx).is_empty());
    // The adapter was told, in its own names, the folder and the environment the
    // configuration is run with; not its arguments, as its debug part names another
    // program than the one that is run.
    let told = std::fs::read_to_string(&started).unwrap();
    let told: serde_json::Value = serde_json::from_str(&told).unwrap();
    let expected = serde_json::json!({
        "program": "deal",
        "folder": app.join("table"),
        "environment": ["SUIT=hearts"],
    });
    assert_eq!(told, expected);

    // Not twice, and not with a debugger nobody declared: the user is told.
    debug(1, cx);
    debug(4, cx);
    assert_eq!(
        notified(cx),
        [
            "Deal is being debugged already: stop it first.",
            "Lost is debugged with nobody, which is not installed.",
        ]
    );
    let sessions = workspace.read_with(cx, |workspace, _| workspace.debug_sessions().len());
    assert_eq!(sessions, 1);
}

#[cfg(unix)]
#[gpui::test]
fn what_is_debugged_is_built_first_and_not_debugged_if_that_fails(cx: &mut TestAppContext) {
    let folder = TestFolder::new("debug-build", &["cards.toml", "a.card"]);
    let real = folder.0.canonicalize().unwrap();
    let (workspace, cx) = open_workspace(cx);
    cx.update(|_, cx| {
        let kinds = cx.default_global::<ProjectKindRegistry>();
        let cards = |name: &str| name == "cards.toml";
        kinds.register("cards", "deck", cards).unwrap();
        let all = cx.default_global::<RunConfigurations>();
        all.register("cards", vec!["deck".into()], |_, _| {})
            .unwrap();
        let debugger = DeclaredDebugger {
            owner: "cards".into(),
            owner_name: "Cards".into(),
            id: "card-debug".into(),
            languages: vec!["card".into()],
            program: fake_debug_adapter().to_string_lossy().into_owned(),
            args: Vec::new(),
            configurations: Vec::new(),
            launch: DebugLaunchFields::default(),
        };
        cx.default_global::<DebuggerRegistry>().register(debugger);
    });
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&real, window, cx).unwrap();
        workspace.select_panel(&DebugPanel::ID.into(), cx);
    });
    let panel = workspace.read_with(cx, |workspace, _| {
        let view = workspace.panel_view(DebugPanel::ID).unwrap().clone();
        view.downcast::<DebugPanel>().unwrap()
    });
    // Waits for the roots to be found, and for the programs, real processes, until `done`.
    let wait = |done: &dyn Fn(&mut gpui::VisualTestContext) -> bool,
                cx: &mut gpui::VisualTestContext| {
        let start = std::time::Instant::now();
        while !done(cx) {
            assert!(start.elapsed() < std::time::Duration::from_secs(20));
            workspace.update(cx, |workspace, cx| {
                workspace.refresh_project_roots(cx);
                workspace.sync_run_roots(cx);
            });
            std::thread::sleep(std::time::Duration::from_millis(20));
            cx.run_until_parked();
        }
    };
    let roots =
        |cx: &mut gpui::VisualTestContext| workspace.read_with(cx, |it, _| it.run_roots().count());
    wait(&|cx| roots(cx) >= 1, cx);

    // Deal is debugged once this shell command, run in the root, ends well.
    let debug = |build: &str, cx: &mut gpui::VisualTestContext| {
        let deal = RunConfiguration {
            id: "deal".into(),
            label: "Deal".into(),
            program: "true".into(),
            args: Vec::new(),
            cwd: None,
            env: Vec::new(),
            debug: Some(RunDebug {
                debugger: "card-debug".into(),
                start: DebugStart::Launch,
                arguments: serde_json::Value::Null,
                build: Some(BuildStep {
                    program: "sh".into(),
                    args: vec!["-c".into(), build.into()],
                    cwd: None,
                    env: vec![("DECK".into(), "full".into())],
                }),
            }),
        };
        cx.update(|_, cx| {
            let all = cx.global_mut::<RunConfigurations>();
            assert!(all.set("cards", &real, vec![deal]));
        });
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.debug_run("cards", &real, "deal", window, cx);
        });
        cx.run_until_parked();
    };
    let sessions = |cx: &mut gpui::VisualTestContext| -> Vec<xm_project::DebugSessionId> {
        workspace.read_with(cx, |workspace, _| {
            let sessions = workspace.debug_sessions();
            sessions.iter().map(|session| session.id).collect()
        })
    };
    let notified = |cx: &mut gpui::VisualTestContext| -> Vec<String> {
        cx.update(|_, cx| {
            let center = NotificationCenter::global(cx);
            let texts = center.read(cx).shown().map(|(_, it)| it.text.to_string());
            texts.collect()
        })
    };
    let status = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, _| {
            let status = workspace.run_status("cards", &real, "Build Deal");
            status.cloned()
        })
    };
    let rows = |cx: &mut gpui::VisualTestContext| {
        let rows = panel.read_with(cx, |panel, cx| panel.run_rows(cx));
        rows.len() - 1 // The root's.
    };

    // It fails: the user is told where to read why, and nothing is debugged. It is not
    // something that can be run again either.
    debug("echo no $DECK deck; exit 3", cx);
    wait(&|cx| !notified(cx).is_empty(), cx);
    let refused = "Deal was not built, so it is not debugged. \
                   \u{201c}Build Deal\u{201d} in the Output panel says why.";
    assert_eq!(notified(cx), [refused]);
    assert_eq!((sessions(cx), rows(cx)), (Vec::new(), 1));
    let printed = cx.update(|_, cx| {
        let channels = cx.default_global::<OutputChannels>();
        let mut all = channels.iter();
        let id = all.find(|(_, title)| title.as_ref() == "Build Deal");
        let id = id.map(|(id, _)| id.clone()).expect("it has a channel");
        channels.text(&id).unwrap()
    });
    assert!(printed.contains("\nno full deck\n"), "{printed}");
    assert!(!workspace.update(cx, |workspace, cx| workspace.run_last(cx)));

    // While it goes it is listed, to stop and not to start again, and is not started
    // twice. Stopped, that is all.
    debug("sleep 30", cx);
    assert_eq!((status(cx), rows(cx)), (Some(RunStatus::Running), 2));
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.debug_run("cards", &real, "deal", window, cx);
    });
    assert_eq!(notified(cx).last().unwrap(), "Deal is being built already.");
    cx.run_until_parked();
    assert!(cx.debug_bounds("run-restart-2").is_none());
    let stop = cx.debug_bounds("run-stop-2").expect("it can be stopped");
    cx.simulate_click(stop.center(), gpui::Modifiers::default());
    wait(&|cx| status(cx) == Some(RunStatus::Stopped), cx);
    assert_eq!((sessions(cx), rows(cx)), (Vec::new(), 1));
    assert_eq!(notified(cx).len(), 2);

    // It ends well: the session starts, and when it is restarted it is built again.
    debug("echo built >> log", cx);
    wait(&|cx| sessions(cx).len() == 1, cx);
    let first = sessions(cx);
    workspace.update(cx, |workspace, _| workspace.restart_debug_session(first[0]));
    wait(&|cx| sessions(cx).len() == 1 && sessions(cx) != first, cx);
    let log = std::fs::read_to_string(real.join("log")).unwrap();
    assert_eq!(log, "built\nbuilt\n");
    assert_eq!(notified(cx).len(), 2);
}

#[gpui::test]
fn a_compound_runs_debugs_and_stops_its_run_configurations_together(cx: &mut TestAppContext) {
    let folder = TestFolder::new("compound-runs", &["app/cards.toml", "app/a.card"]);
    let real = folder.0.canonicalize().unwrap();
    let app = real.join("app");
    let file = real.join(USER_RUN_FILE);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let text = "[[run]]\nname = \"Wait\"\nprogram = \"sleep\"\nargs = [\"30\"]\n\
                [[compound]]\nname = \"All\"\n\
                runs = [\"Wait\", { name = \"Deal\", root = \"app\" }, \"Lost\"]\n";
    std::fs::write(&file, text).unwrap();
    let (workspace, cx) = open_workspace(cx);
    cx.update(|_, cx| {
        let kinds = cx.default_global::<ProjectKindRegistry>();
        let cards = |name: &str| name == "cards.toml";
        kinds.register("cards", "deck", cards).unwrap();
        let all = cx.default_global::<RunConfigurations>();
        all.register("cards", vec!["deck".into()], |_, _| {})
            .unwrap();
        let debugger = DeclaredDebugger {
            owner: "cards".into(),
            owner_name: "Cards".into(),
            id: "card-debug".into(),
            languages: vec!["card".into()],
            program: fake_debug_adapter().to_string_lossy().into_owned(),
            args: Vec::new(),
            configurations: vec![DeclaredDebugConfiguration {
                name: "Debug card".into(),
                start: DebugStart::Launch,
                arguments: std::rc::Rc::new(|_| serde_json::Value::Null),
            }],
            launch: DebugLaunchFields::default(),
        };
        cx.default_global::<DebuggerRegistry>().register(debugger);
    });
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&real, window, cx).unwrap();
        workspace.select_panel(&DebugPanel::ID.into(), cx);
    });
    let panel = workspace.read_with(cx, |workspace, _| {
        let view = workspace.panel_view(DebugPanel::ID).unwrap().clone();
        view.downcast::<DebugPanel>().unwrap()
    });
    // Waits for the roots to be found, and for the programs, real processes, until `done`.
    let wait = |done: &dyn Fn(&mut gpui::VisualTestContext) -> bool,
                cx: &mut gpui::VisualTestContext| {
        let start = std::time::Instant::now();
        while !done(cx) {
            assert!(start.elapsed() < std::time::Duration::from_secs(20));
            workspace.update(cx, |workspace, cx| {
                workspace.refresh_project_roots(cx);
                workspace.sync_run_roots(cx);
            });
            std::thread::sleep(std::time::Duration::from_millis(20));
            cx.run_until_parked();
        }
    };
    wait(
        &|cx| workspace.read_with(cx, |workspace, _| workspace.run_roots().count()) == 2,
        cx,
    );
    let set_deal = |build: Option<BuildStep>, cx: &mut gpui::VisualTestContext| {
        let deal = RunConfiguration {
            id: "deal".into(),
            label: "Deal".into(),
            program: "sleep".into(),
            args: vec!["30".into()],
            cwd: None,
            env: Vec::new(),
            debug: Some(RunDebug {
                debugger: "card-debug".into(),
                start: DebugStart::Launch,
                arguments: serde_json::Value::Null,
                build,
            }),
        };
        cx.update(|_, cx| {
            let all = cx.global_mut::<RunConfigurations>();
            assert!(all.set("cards", &app, vec![deal]));
        });
    };
    set_deal(None, cx);
    // The compound's row, what runs and what is being debugged.
    let state = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        let rows = panel.read_with(cx, |panel, cx| panel.compound_rows(cx));
        let [row] = &rows[..] else {
            panic!("not one compound: {rows:?}");
        };
        assert_eq!((row.name.as_str(), row.debuggable), ("All", true));
        workspace.read_with(cx, |workspace, _| {
            let running = |run: &&RunState| run.status == RunStatus::Running;
            let runs = workspace.runs().filter(running);
            let mut runs: Vec<String> = runs.map(|run| run.label.clone()).collect();
            runs.sort();
            let sessions = workspace.debug_sessions();
            let debugged = sessions.iter().map(|it| it.configuration.to_string());
            (row.going, runs, debugged.collect::<Vec<_>>())
        })
    };
    let click = |button: &'static str, cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        let bounds = cx.debug_bounds(button).expect("the panel shows it");
        cx.simulate_click(bounds.center(), gpui::Modifiers::default());
    };
    let notified = |cx: &mut gpui::VisualTestContext| -> Vec<String> {
        cx.update(|_, cx| {
            let center = NotificationCenter::global(cx);
            let texts = center.read(cx).shown().map(|(_, it)| it.text.to_string());
            texts.collect()
        })
    };
    let none: (bool, Vec<String>, Vec<String>) = (false, Vec::new(), Vec::new());
    assert_eq!(state(cx), none);

    // Run starts all of it, of both roots; what it names that is not there is told.
    click("compound-start-0", cx);
    let both = vec!["Deal".to_string(), "Wait".to_string()];
    assert_eq!(state(cx), (true, both, Vec::new()));
    assert_eq!(notified(cx), ["All: nothing to run is called Lost."]);
    // Stop ends all of it.
    click("compound-stop-0", cx);
    wait(&|cx| state(cx) == none, cx);

    // Debug: what says how is debugged, the rest is run. Stop ends both.
    click("compound-debug-0", cx);
    let mixed = (true, vec!["Wait".to_string()], vec!["Deal".to_string()]);
    assert_eq!(state(cx), mixed);
    click("compound-stop-0", cx);
    wait(&|cx| state(cx) == none, cx);

    // What is being built to be debugged goes too, and is stopped with the rest.
    let build = BuildStep {
        program: "sleep".into(),
        args: vec!["30".into()],
        cwd: None,
        env: Vec::new(),
    };
    set_deal(Some(build), cx);
    click("compound-debug-0", cx);
    let building = vec!["Build Deal".to_string(), "Wait".to_string()];
    assert_eq!(state(cx), (true, building, Vec::new()));
    click("compound-stop-0", cx);
    wait(&|cx| state(cx) == none, cx);
}

#[gpui::test]
fn the_status_bar_shows_the_server_of_the_active_file(cx: &mut TestAppContext) {
    let files = ["app/cards.toml", "app/a.card", "loose.card", "notes.txt"];
    let folder = TestFolder::new("server-status", &files);
    let (workspace, cx) = open_workspace(cx);
    // This one answers the greeting and dies.
    cx.update(|_, cx| declare_card_server(&["--crash".to_owned()], cx));
    // The state of each server shown: `None` for one that is not for the active file.
    let shown = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        let marks = workspace.read_with(cx, |workspace, cx| workspace.server_marks(cx));
        marks.iter().map(|mark| mark.state).collect::<Vec<_>>()
    };
    let open = |name: &str, cx: &mut gpui::VisualTestContext| {
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_file(folder.0.join(name), window, cx)
        });
    };
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap();
    });
    expect_project_roots(&workspace, &[("app", "cards/deck")], cx);
    open("app/a.card", cx);
    assert_eq!(shown(cx), []);
    assert!(cx.debug_bounds("language-servers").is_none());

    // Started: shown at once, though it has not answered.
    workspace.update(cx, |workspace, cx| {
        workspace.refresh_language_servers(cx);
        let marks = workspace.server_marks(cx);
        assert_eq!(marks.len(), 1);
        assert_eq!(marks[0].state, Some(LanguageServerState::Starting));
    });

    // It follows what becomes of the server.
    let start = std::time::Instant::now();
    while shown(cx) != [Some(LanguageServerState::Failed)] {
        let waited = start.elapsed() < std::time::Duration::from_secs(20);
        assert!(waited, "timed out waiting for the server to die");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let item = cx.debug_bounds("language-servers").expect("drawn");
    let dot = cx.debug_bounds("language-server-dot").expect("drawn");
    assert!(item.intersects(&dot));

    // And the active tab: a file in no root of the server, one in no language, no file.
    open("loose.card", cx);
    assert_eq!(shown(cx), [None]);
    open("notes.txt", cx);
    assert_eq!(shown(cx), [None]);
    cx.simulate_keystrokes("cmd-n");
    assert_eq!(shown(cx), [None]);
    open("app/a.card", cx);
    assert_eq!(shown(cx), [Some(LanguageServerState::Failed)]);
}

#[gpui::test]
fn the_servers_popup_stops_restarts_and_shows_the_output_of_a_server(cx: &mut TestAppContext) {
    let files = [
        "app/cards.toml",
        "app/a.card",
        "lib/cards.toml",
        "lib/b.card",
    ];
    let folder = TestFolder::new("servers-popup", &files);
    let log = TestFolder::new("servers-popup-log", &["log"]);
    let log = log.0.join("log");
    let (workspace, cx) = open_workspace(cx);
    cx.update(|_, cx| {
        declare_card_server(&[format!("--log={}", log.display())], cx);
        let panels = cx.default_global::<BottomPanelRegistry>();
        panels
            .register(
                OutputPanel::ID,
                "Output",
                xm_icons::Icon::Logs,
                OutputPanel::build(),
            )
            .unwrap();
    });
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap();
        workspace.open_file(folder.0.join("app/a.card"), window, cx);
        workspace.open_file(folder.0.join("lib/b.card"), window, cx);
    });
    let roots = [("app", "cards/deck"), ("lib", "cards/deck")];
    expect_project_roots(&workspace, &roots, cx);
    // (about, state, whether it is for the active file), in the order of the popup, once
    // the servers are as expected.
    use LanguageServerState::{Ready, Stopped};
    let expect = |expected: [(&str, LanguageServerState, bool); 2],
                  cx: &mut gpui::VisualTestContext| {
        let start = std::time::Instant::now();
        loop {
            workspace.update(cx, |workspace, cx| workspace.refresh_language_servers(cx));
            cx.run_until_parked();
            let rows = workspace.read_with(cx, |workspace, cx| workspace.server_rows(cx));
            let short = rows
                .iter()
                .map(|row| (row.about.as_ref(), row.state, row.for_active_file));
            if short.eq(expected) {
                return rows.iter().map(|row| row.serial).collect::<Vec<_>>();
            }
            let waited = start.elapsed() < std::time::Duration::from_secs(20);
            assert!(waited, "timed out: {rows:?}");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    };
    // How many times the server was told that the document is open.
    let opened = |name: &str| {
        let log = std::fs::read_to_string(&log).unwrap();
        let of_it = |line: &&str| line.contains("didOpen") && line.contains(name);
        log.lines().filter(of_it).count()
    };
    let is_open = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |it, _| it.status_popup.is_some())
    };
    let click = |selector: String, cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        let bounds = cx.debug_bounds(Box::leak(selector.into_boxed_str()));
        cx.simulate_click(bounds.expect("drawn").center(), Modifiers::default());
    };

    let serials = expect(
        [("card · lib", Ready, true), ("card · app", Ready, false)],
        cx,
    );
    let lib = serials[0];

    // Escape and a click outside close it, and the keyboard goes back to the editor.
    let editor = workspace.read_with(cx, |it, cx| it.active_editor(cx).unwrap());
    let has_keyboard = |cx: &mut gpui::VisualTestContext| {
        cx.update(|window, cx| editor.focus_handle(cx).is_focused(window))
    };
    click("language-servers".into(), cx);
    assert!(is_open(cx) && !has_keyboard(cx));
    cx.simulate_keystrokes("escape");
    assert!(!is_open(cx) && has_keyboard(cx));
    click("language-servers".into(), cx);
    cx.simulate_click(gpui::point(px(300.0), px(200.0)), Modifiers::default());
    assert!(!is_open(cx));
    click("language-servers".into(), cx);
    // A click inside does not, nor does one on a button.
    click("language-servers-popup".into(), cx);
    assert!(is_open(cx));

    // Stopped, it stays stopped.
    click(format!("server-stop-{lib}"), cx);
    let stopped = [("card · lib", Stopped, true), ("card · app", Ready, false)];
    for _ in 0..3 {
        assert_eq!(expect(stopped, cx), serials);
    }
    let marks = workspace.read_with(cx, |workspace, cx| workspace.server_marks(cx));
    assert_eq!(marks[0].state, Some(Stopped));
    assert!(is_open(cx));

    // Restarted, it is another one in the same place, told of what is open.
    assert_eq!(opened("b.card"), 1);
    click(format!("server-restart-{lib}"), cx);
    let again = expect(
        [("card · lib", Ready, true), ("card · app", Ready, false)],
        cx,
    );
    assert_ne!(again[0], lib);
    assert_eq!(again[1], serials[1]);
    let start = std::time::Instant::now();
    while opened("b.card") < 2 {
        assert!(start.elapsed() < std::time::Duration::from_secs(20));
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    // One that runs is stopped first.
    click(format!("server-restart-{}", again[0]), cx);
    let third = expect(
        [("card · lib", Ready, true), ("card · app", Ready, false)],
        cx,
    );
    assert_ne!(third[0], again[0]);

    // Its output, in the panel: the popup is in the way, so it closes.
    click(format!("server-output-{}", third[0]), cx);
    cx.run_until_parked();
    assert!(!is_open(cx));
    workspace.read_with(cx, |workspace, cx| {
        let id = SharedString::from(OutputPanel::ID);
        assert_eq!(workspace.active_bottom_panel(), Some(&id));
        let (_, view) = &workspace.bottom_panel_views[&id];
        let panel = view.clone().downcast::<OutputPanel>().ok().unwrap();
        let shown = panel.read(cx).shown(cx);
        assert_eq!(shown, workspace.server_channel(third[0]));
        let text = cx.global::<OutputChannels>().text(&shown.unwrap()).unwrap();
        assert_eq!(
            text.matches("[The language server was stopped.]").count(),
            2
        );
    });
}

#[gpui::test]
fn the_users_run_file_is_opened_and_written_with_an_example_if_missing(cx: &mut TestAppContext) {
    use crate::user_run_configurations::{USER_RUN_EXAMPLE, parse_user_file};

    // The example adds nothing as it is written; without the marks it is one configuration
    // that can be debugged.
    let home = std::path::Path::new("/home");
    assert_eq!(
        parse_user_file(USER_RUN_EXAMPLE, home),
        Ok((Vec::new(), Vec::new()))
    );
    let without_marks: Vec<_> = USER_RUN_EXAMPLE
        .lines()
        .skip(2)
        .map(|line| {
            line.strip_prefix("# ")
                .or(line.strip_prefix('#'))
                .unwrap_or(line)
        })
        .collect();
    let (runs, compounds) = parse_user_file(&without_marks.join("\n"), home).unwrap();
    let [serve] = &runs[..] else {
        panic!("one configuration: {runs:?}");
    };
    assert_eq!(
        (serve.label.as_str(), serve.program.as_str()),
        ("Serve", "cargo")
    );
    assert_eq!(serve.args, ["run", "--", "--port", "8080"]);
    assert!(serve.debug.is_some() && compounds.is_empty());

    // Without a folder there is no file to show.
    let folder = TestFolder::new("edit-run-file", &["a.txt"]);
    let real = folder.0.canonicalize().unwrap();
    let file = real.join(USER_RUN_FILE);
    let (workspace, cx) = open_workspace(cx);
    cx.dispatch_action(EditRunConfigurations);
    cx.run_until_parked();
    assert_eq!(
        told(cx),
        ["Open a folder first: run configurations are kept in it."]
    );
    assert!(!file.exists());

    // The command writes the example and shows the file in a tab.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&real, window, cx).unwrap();
        workspace.select_panel(&DebugPanel::ID.into(), cx);
    });
    cx.run_until_parked();
    let shown = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, _| {
            let files = workspace.open_files.iter();
            files.map(|file| file.path.clone()).collect::<Vec<_>>()
        })
    };
    assert_eq!(shown(cx), Vec::<std::path::PathBuf>::new());
    cx.dispatch_action(EditRunConfigurations);
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), USER_RUN_EXAMPLE);
    assert_eq!(shown(cx), std::slice::from_ref(&file));
    assert_eq!(told(cx).len(), 1, "nothing more to tell");

    // The button of the panel shows the one that is there, as the user left it.
    std::fs::write(&file, "[[run]]\nname = \"Mine\"\nprogram = \"true\"\n").unwrap();
    workspace.update_in(cx, |workspace, window, cx| {
        let view = workspace.area.pane.read(cx).active_view().cloned().unwrap();
        workspace.close_view(view.entity_id(), window, cx);
    });
    cx.run_until_parked();
    let button = cx
        .debug_bounds("run-edit")
        .expect("the button of the panel");
    cx.simulate_click(button.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(std::fs::read_to_string(&file).unwrap().contains("Mine"));
    assert_eq!(shown(cx), [file]);
}

#[test]
fn what_a_configuration_is_run_with_fills_what_its_debugger_names_and_was_left_out() {
    use serde_json::json;
    let run = RunConfiguration {
        id: "serve".into(),
        label: "Serve".into(),
        program: "bin/server".into(),
        args: vec!["--port".into(), "8080".into()],
        cwd: Some("app".into()),
        env: vec![("LOG".into(), "debug".into())],
        debug: None,
    };
    let root = std::path::Path::new("/ws");
    let all = DebugLaunchFields {
        program: Some("program".into()),
        args: Some("args".into()),
        cwd: Some("cwd".into()),
        env: Some("env".into()),
        env_as_list: false,
    };
    let filled =
        |fields: &DebugLaunchFields, mut told: serde_json::Value, run: &RunConfiguration| {
            fields.fill(&mut told, run, root);
            told
        };
    // Nothing said: everything is the configuration's. A path is from its folder.
    let expected = json!({
        "program": "/ws/app/bin/server",
        "args": ["--port", "8080"],
        "cwd": "/ws/app",
        "env": {"LOG": "debug"},
    });
    assert_eq!(filled(&all, serde_json::Value::Null, &run), expected);
    // What the debug part says stays, and with a program of its own, so do the arguments
    // it does not give.
    let told = json!({"program": "/other", "env": {"A": "b"}, "stopOnEntry": true});
    let expected = json!({
        "program": "/other",
        "env": {"A": "b"},
        "stopOnEntry": true,
        "cwd": "/ws/app",
    });
    assert_eq!(filled(&all, told, &run), expected);
    assert_eq!(filled(&all, json!({"args": []}), &run)["args"], json!([]));

    // A name is looked for in the PATH; the root is the folder of one without its own; an
    // environment as a list; no environment at all is not written.
    let list = DebugLaunchFields {
        env_as_list: true,
        ..all.clone()
    };
    let plain = RunConfiguration {
        program: "server".into(),
        cwd: None,
        ..run.clone()
    };
    let expected = json!({
        "program": "server",
        "args": ["--port", "8080"],
        "cwd": "/ws",
        "env": ["LOG=debug"],
    });
    assert_eq!(filled(&list, json!({}), &plain), expected);
    let bare = RunConfiguration {
        env: Vec::new(),
        ..plain
    };
    assert!(filled(&list, json!({}), &bare).get("env").is_none());

    // What the debugger does not name is not filled: the arguments never without the
    // program, and nothing at all by one that names nothing.
    let some = DebugLaunchFields {
        program: None,
        cwd: None,
        ..all
    };
    assert_eq!(
        filled(&some, json!({}), &run),
        json!({"env": {"LOG": "debug"}})
    );
    let none = DebugLaunchFields::default();
    assert_eq!(filled(&none, json!({"a": 1}), &run), json!({"a": 1}));
    // What is not a table of arguments is left as it is.
    assert_eq!(filled(&list, json!([1]), &run), json!([1]));
}

#[gpui::test]
fn a_run_configuration_is_added_to_the_users_file_from_a_template(cx: &mut TestAppContext) {
    use crate::run_templates::{run_templates, unused_run_name};
    use crate::user_run_configurations::parse_user_file;

    let declared = |id: &'static str, takes_program: bool, named: bool| DeclaredDebugger {
        owner: "cards".into(),
        owner_name: "Cards".into(),
        id: id.into(),
        languages: vec!["card".into()],
        program: "adapter".into(),
        args: Vec::new(),
        configurations: match named {
            true => vec![DeclaredDebugConfiguration {
                name: "Deal a file".into(),
                start: DebugStart::Attach,
                arguments: std::rc::Rc::new(|variable| {
                    let (file, root) = (variable("file"), variable("root"));
                    serde_json::json!({"deck": file, "in": root, "fast": true, "n": [1, "a b"],
                        "odd key": null, "more": {"x": 1.5}, "none": {}})
                }),
            }],
            false => Vec::new(),
        },
        launch: DebugLaunchFields {
            program: takes_program.then(|| "program".into()),
            ..DebugLaunchFields::default()
        },
    };
    let debuggers = [
        declared("card-debug", true, false),
        declared("deck-debug", false, true),
    ];
    let templates = run_templates(&debuggers);
    let titles: Vec<_> = templates.iter().map(|it| it.title.as_str()).collect();
    let expected = [
        "Run a program",
        "Run and debug with card-debug (Cards)",
        "Run and debug with deck-debug (Cards)",
        "deck-debug: Deal a file",
    ];
    assert_eq!(titles, expected);

    // Each is an entry the file takes, alone and after the others.
    let home = std::path::Path::new("/home");
    let mut file = String::new();
    for template in &templates {
        let name = unused_run_name(&file);
        let entry = template.text(&name);
        assert!(parse_user_file(&entry, home).is_ok(), "{entry}");
        file += &format!("{entry}\n");
    }
    let (runs, _) = parse_user_file(&file, home).unwrap();
    let names: Vec<_> = runs.iter().map(|run| run.label.as_str()).collect();
    let expected = [
        "New Configuration",
        "New Configuration 2",
        "New Configuration 3",
        "New Configuration 4",
    ];
    assert_eq!(names, expected);
    // A debugger that takes the program that is run is told nothing more; another has a
    // place for what its adapter is told; a named one brings that, with places to fill in.
    let debug = |index: usize| runs[index].debug.clone().unwrap();
    assert!(runs[0].debug.is_none());
    assert_eq!(
        (debug(1).debugger.as_str(), debug(1).arguments.clone()),
        ("card-debug", serde_json::json!({}))
    );
    assert!(
        templates[1].text("x").contains("and Debug debugs")
            && !templates[1].text("x").contains("arguments")
    );
    assert!(templates[2].text("x").contains("arguments = {}"));
    let expected = serde_json::json!({"deck": "/home/FILE", "in": "/home", "fast": true,
        "n": [1, "a b"], "more": {"x": 1.5}, "none": {}});
    assert_eq!(
        (debug(3).start, debug(3).arguments),
        (DebugStart::Attach, expected)
    );
    // A name in a comment is not used; one with a quote is written as TOML does.
    assert_eq!(
        unused_run_name("# name = \"New Configuration\"\n"),
        "New Configuration"
    );
    assert!(parse_user_file(&templates[0].text("a \"b\""), home).is_ok());

    // In the window: without a folder there is nowhere to add to.
    let folder = TestFolder::new("add-run", &["a.txt"]);
    let real = folder.0.canonicalize().unwrap();
    let file = real.join(USER_RUN_FILE);
    let (workspace, cx) = open_workspace(cx);
    cx.dispatch_action(AddRunConfiguration);
    cx.run_until_parked();
    assert_eq!(
        told(cx),
        ["Open a folder first: run configurations are kept in it."]
    );

    // The button of the panel shows what there is; the first is taken with Enter. The
    // file is made, with its example, and the entry comes after it, in its editor.
    cx.update(|_, cx| {
        let registry = cx.default_global::<DebuggerRegistry>();
        registry.register(declared("card-debug", true, false));
    });
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&real, window, cx).unwrap();
        workspace.select_panel(&DebugPanel::ID.into(), cx);
    });
    cx.run_until_parked();
    let button = cx.debug_bounds("run-add").expect("the button of the panel");
    cx.simulate_click(button.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(workspace.read_with(cx, |workspace, _| workspace.command_palette.is_some()));
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    let shown = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, cx| {
            let view = workspace.area.pane.read(cx).active_view().cloned().unwrap();
            let editor = view.downcast::<Editor>().unwrap().read(cx);
            let head = editor.selections().primary().head();
            let line = editor.buffer().offset_to_point(head).unwrap().line;
            (editor.buffer().text(), line)
        })
    };
    let (text, line) = shown(cx);
    let example = crate::user_run_configurations::USER_RUN_EXAMPLE;
    let plain = templates[0].text("New Configuration");
    assert_eq!(text, format!("{example}\n{plain}"));
    assert_eq!(text.lines().nth(line), Some("[[run]]"));
    // Not saved yet: it is the user's to finish, and to undo.
    assert_eq!(std::fs::read_to_string(&file).unwrap(), example);

    // Another, with the debugger, gets a name of its own after what is there, comments
    // and all; undo takes it back.
    workspace.update_in(cx, |workspace, window, cx| {
        let templates = run_templates(cx.global::<DebuggerRegistry>().debuggers());
        workspace.add_run_template(&templates[1], window, cx);
    });
    cx.run_until_parked();
    let (text, line) = shown(cx);
    let second = templates[1].text("New Configuration 2");
    assert_eq!(text, format!("{example}\n{plain}\n{second}"));
    assert_eq!(text.lines().nth(line), Some("[[run]]"));
    assert!(line > example.lines().count() + 2);
    assert!(parse_user_file(&text, &real).unwrap().0.len() == 2);
    cx.simulate_keystrokes("cmd-z");
    cx.run_until_parked();
    assert_eq!(shown(cx).0, format!("{example}\n{plain}"));
}

#[gpui::test]
fn what_is_wrong_in_the_users_run_file_is_marked_where_it_is(cx: &mut TestAppContext) {
    use crate::user_run_configurations::user_file_problem;

    // Where: the place the parser says, or the header of the entry that is refused.
    let home = std::path::Path::new("/home");
    let marked = |text: &str| {
        user_file_problem(text, home).map(|(range, message)| (text[range].to_owned(), message))
    };
    let good = "[[run]]\nname = \"A\"\nprogram = \"a\"\n";
    assert_eq!(marked(good), None);
    assert_eq!(marked(""), None);
    let (place, message) = marked("[[run]]\nname = \"A\"\nprogram = 3\n").unwrap();
    assert_eq!(place, "3");
    assert!(message.contains("string"), "{message}");
    let (place, _) = marked("[[run]]\nname = \n").unwrap();
    assert!(place.len() <= 1, "{place:?}");
    let second = format!("{good}\n  [[run]]  # the other\nname = \"B\"\nprogram = \" \"\n");
    let expected = ("[[run]]  # the other", "run 2: 'program' must not be empty");
    assert_eq!(
        marked(&second),
        Some((expected.0.into(), expected.1.into()))
    );
    let compound = format!("{good}[[compound]]\nname = \"All\"\nruns = []\n");
    let expected = ("[[compound]]", "compound 1: 'runs' must not be empty");
    assert_eq!(
        marked(&compound),
        Some((expected.0.into(), expected.1.into()))
    );

    // In the window: the file of the open folder is marked as it is opened.
    let folder = TestFolder::new("run-marks", &["a.txt"]);
    let real = folder.0.canonicalize().unwrap();
    let file = real.join(USER_RUN_FILE);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let wrong = "[[run]]\nname = \"A\"\nprogram = \"\"\n";
    std::fs::write(&file, wrong).unwrap();
    // Another file of that name, elsewhere in the folder, is not the user's.
    let other = real.join("sub").join(USER_RUN_FILE);
    std::fs::create_dir_all(other.parent().unwrap()).unwrap();
    std::fs::write(&other, wrong).unwrap();
    let (workspace, cx) = open_workspace(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&real, window, cx).unwrap();
        workspace.open_file(&other, window, cx);
        workspace.open_file(&file, window, cx);
    });
    cx.run_until_parked();
    let found = |path: &std::path::Path, cx: &mut gpui::VisualTestContext| {
        let found = workspace.read_with(cx, |workspace, _| workspace.diagnostics_of(path));
        let short = |it: &Diagnostic| {
            let problem = &it.problem;
            (it.range.clone(), problem.message.clone(), problem.severity)
        };
        found.iter().map(short).collect::<Vec<_>>()
    };
    let underlined = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, cx| {
            let view = workspace.area.pane.read(cx).active_view().cloned().unwrap();
            let editor = view.downcast::<Editor>().unwrap().read(cx);
            let ends = |it: &xm_editor::Underline| (it.range.start, it.range.end);
            editor.underlines().iter().map(ends).collect::<Vec<_>>()
        })
    };
    let message = "run 1: 'program' must not be empty".to_owned();
    assert_eq!(found(&file, cx), [(0..7, message, Severity::Error)]);
    // It is one of the problems of the window, counted without any language server.
    let listed = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, _| {
            let problems = workspace.problems();
            let start = problems.get(&*file).map(|it| (it.len(), it[0].start()));
            let place = start.map(|(count, at)| (count, at.line, at.character));
            (place, workspace.problems_status())
        })
    };
    assert_eq!(listed(cx), (Some((1, 0, 0)), Some((1, 0))));
    assert_eq!(found(&other, cx), []);
    assert_eq!(underlined(cx), [(0, 7)]);
    // Hover on it says why, and who says it.
    cx.simulate_keystrokes("cmd-k cmd-i");
    let said = workspace.read_with(cx, |workspace, cx| {
        let view = workspace.area.pane.read(cx).active_view().cloned().unwrap();
        view.downcast::<Editor>().unwrap().read(cx).hover_text()
    });
    let expected = "xmide: run 1: 'program' must not be empty";
    assert_eq!(said.as_deref(), Some(expected));
    cx.simulate_keystrokes("escape");

    // It follows what is typed, before it is saved: another mistake, then none.
    let edit = |from: &str, to: &str, cx: &mut gpui::VisualTestContext| {
        workspace.update(cx, |workspace, cx| {
            let view = workspace.area.pane.read(cx).active_view().cloned().unwrap();
            let editor = view.downcast::<Editor>().unwrap();
            let document = editor.read(cx).document().clone();
            document.update(cx, |document, cx| {
                let start = document.buffer().text().find(from).unwrap();
                document.replace(&[(start..start + from.len(), to)], cx);
            });
        });
        cx.run_until_parked();
    };
    edit("program = \"\"", "program = 7", cx);
    let [(range, message, _)] = &found(&file, cx)[..] else {
        panic!("not one problem");
    };
    assert_eq!((range.clone(), message.contains("string")), (29..30, true));
    assert_eq!(underlined(cx), [(29, 30)]);
    assert_eq!(listed(cx), (Some((1, 2, 10)), Some((1, 0))));
    edit("program = 7", "program = \"a\"", cx);
    assert_eq!(found(&file, cx), []);
    assert_eq!(underlined(cx), []);
    assert_eq!(listed(cx), (None, None));
    // Wrong again, and closed: nobody looks at it any more.
    edit("program = \"a\"", "program = 7", cx);
    assert_eq!(listed(cx).1, Some((1, 0)));
    workspace.update(cx, |workspace, _| {
        workspace.open_files.retain(|it| it.path != file)
    });
    assert_eq!(listed(cx), (None, None));
}

#[gpui::test]
fn the_symbols_of_the_project_are_asked_of_every_server_that_has_them(cx: &mut TestAppContext) {
    use xm_lsp::lsp_types::{Position, SymbolKind};

    // A server for each project, which the fake one behaves by the name of: one answers in
    // the older form, one in the newer, one refuses, and one never answers.
    let roots = ["app", "lib", "broken", "deaf"];
    let files: Vec<String> = roots
        .iter()
        .flat_map(|root| [format!("{root}/cards.toml"), format!("{root}/a.card")])
        .collect();
    let files: Vec<&str> = files.iter().map(String::as_str).collect();
    let folder = TestFolder::new("lsp-symbols", &files);
    let real = folder.0.canonicalize().unwrap();
    let (workspace, cx) = open_workspace(cx);
    let ask = |query: &str, cx: &mut gpui::VisualTestContext| {
        workspace.update(cx, |workspace, cx| workspace.ask_project_symbols(query, cx));
    };
    let state = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, _| {
            let short = |it: &ProjectSymbol| {
                let root = it.path.strip_prefix(&real).unwrap().iter().next().unwrap();
                format!("{} in {}", it.name, root.to_string_lossy())
            };
            let found: Vec<String> = workspace.project_symbols().iter().map(short).collect();
            (found, workspace.project_symbols_pending())
        })
    };
    // Nobody to ask: nothing found, and nothing awaited.
    ask("one", cx);
    assert_eq!(state(cx), (Vec::new(), false));

    cx.update(|_, cx| declare_card_server(&[], cx));
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&real, window, cx).unwrap();
        for root in roots {
            workspace.open_file(real.join(root).join("a.card"), window, cx);
        }
    });
    // Sorted by name, as the roots are.
    let kind = "cards/deck";
    let expected = [
        ("app", kind),
        ("broken", kind),
        ("deaf", kind),
        ("lib", kind),
    ];
    expect_project_roots(&workspace, &expected, cx);
    let wait = |what: &str,
                cx: &mut gpui::VisualTestContext,
                done: &dyn Fn(&mut gpui::VisualTestContext) -> bool| {
        let start = std::time::Instant::now();
        loop {
            workspace.update(cx, |workspace, cx| {
                workspace.refresh_language_servers(cx);
                workspace.sync_documents(cx);
            });
            cx.run_until_parked();
            if done(cx) {
                return;
            }
            let waited = start.elapsed() < std::time::Duration::from_secs(20);
            assert!(waited, "timed out waiting for {what}");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    };
    wait("the servers", cx, &|cx| {
        let servers = workspace.read_with(cx, |workspace, _| workspace.language_servers());
        let ready = |it: &&RunningLanguageServer| it.state == LanguageServerState::Ready;
        servers.iter().filter(ready).count() == roots.len()
    });

    // The two that answer are joined; the one that refuses found nothing; the one that
    // says nothing is still awaited, and keeps nothing from coming.
    ask("shared", cx);
    assert_eq!(state(cx), (Vec::new(), true));
    wait("the answers", cx, &|cx| state(cx).0.len() == 2);
    let (mut found, pending) = state(cx);
    found.sort();
    assert_eq!(found, ["shared in app", "shared in lib"]);
    assert!(pending);
    // What each said of it: a place in the older form, only the file in the newer.
    let symbols = workspace.read_with(cx, |workspace, _| workspace.project_symbols().to_vec());
    let of = |root: &str| {
        let path = real.join(root).join("a.card");
        symbols.iter().find(|it| it.path == path).unwrap().clone()
    };
    assert_eq!(
        (of("app").kind, of("app").position, of("app").container),
        (SymbolKind::VARIABLE, Some(Position::new(2, 2)), None)
    );
    assert_eq!(of("lib").position, None);
    assert_eq!(
        workspace.read_with(cx, |it, _| it.project_symbols_query().to_owned()),
        "shared"
    );

    // In the order of each server, with what the symbol is in.
    ask("_app", cx);
    wait("the answer", cx, &|cx| !state(cx).0.is_empty());
    assert_eq!(state(cx).0, ["one_app in app", "two_app in app"]);
    let symbols = workspace.read_with(cx, |workspace, _| workspace.project_symbols().to_vec());
    assert_eq!(symbols[1].container.as_deref(), Some("deck"));

    // A question asked before the answers to another came: those are dropped.
    ask("lateone", cx);
    ask("two", cx);
    wait("the answers", cx, &|cx| state(cx).0.len() == 2);
    std::thread::sleep(std::time::Duration::from_millis(500));
    cx.run_until_parked();
    let mut found = state(cx).0;
    found.sort();
    assert_eq!(found, ["two_app in app", "two_lib in lib"]);

    // Nothing to look for: what was found is forgotten, and nobody is asked.
    ask("", cx);
    assert_eq!(state(cx), (Vec::new(), false));
}

#[gpui::test]
fn the_settings_of_the_open_folder_are_read_and_what_is_wrong_is_told(cx: &mut TestAppContext) {
    use xm_settings::{Kind, PROJECT_FILE, READ_INTERVAL, Setting, Settings, SettingsRegistry};

    let folder = TestFolder::new("settings", &["a.txt", PROJECT_FILE]);
    let other = TestFolder::new("settings-other", &["b.txt"]);
    let real = folder.0.canonicalize().unwrap();
    std::fs::write(real.join(PROJECT_FILE), "wrap = true\n").unwrap();
    let mut registry = SettingsRegistry::default();
    let wrap = Setting {
        key: "wrap".into(),
        kind: Kind::Bool,
        default: xm_settings::Value::Bool(false),
        description: "For a test.".into(),
        per_language: false,
    };
    registry.register(wrap).unwrap();
    xm_editor::register_settings(&mut registry).unwrap();
    let user_file = other.0.join("settings.toml");
    std::fs::write(&user_file, "nothing = 1\n").unwrap();
    cx.update(|cx| init_settings(registry, Some(user_file.clone()), cx));
    let (workspace, cx) = open_workspace(cx);
    let open = |path: &std::path::Path, cx: &mut gpui::VisualTestContext| {
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_folder(path, window, cx).unwrap();
        });
        cx.run_until_parked();
    };
    let wrap = |cx: &mut gpui::VisualTestContext| {
        let settings = cx.update(|_, cx| Settings::global(cx)).unwrap();
        settings.read_with(cx, |it, _| it.get::<bool>("wrap", Some(&real)))
    };
    let told = |cx: &mut gpui::VisualTestContext| {
        let center = cx.update(|_, cx| NotificationCenter::global(cx));
        let texts = center.read_with(cx, |center, _| {
            let of_settings = center.shown().filter(|(_, it)| it.source == "Settings");
            of_settings.map(|(_, it)| it.text.to_string()).collect()
        });
        let texts: Vec<String> = texts;
        texts
    };

    assert_eq!(wrap(cx), Some(false), "the folder is not open");
    let at_start = format!(
        "{}: 'nothing' is ignored: there is no such setting",
        user_file.display()
    );
    assert_eq!(told(cx), std::slice::from_ref(&at_start));
    open(&folder.0, cx);
    assert_eq!((wrap(cx), told(cx)), (Some(true), vec![at_start.clone()]));

    std::fs::write(real.join(PROJECT_FILE), "wrap = 1\n").unwrap();
    cx.executor().advance_clock(READ_INTERVAL);
    cx.run_until_parked();
    let file = real.join(PROJECT_FILE);
    let expected = format!(
        "{}: 'wrap' is ignored: expected true or false, found 1",
        file.display()
    );
    assert_eq!(
        (wrap(cx), told(cx)),
        (Some(false), vec![at_start, expected])
    );

    // The tab that is open since before the folder follows it, as the status bar does.
    let indentation = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, cx| {
            workspace.indentation_status(cx).unwrap().to_string()
        })
    };
    assert_eq!(indentation(cx), "Tab");
    let text = "wrap = true\neditor = { insert_spaces = true, tab_size = 2 }\n";
    std::fs::write(&file, text).unwrap();
    cx.executor().advance_clock(READ_INTERVAL);
    cx.run_until_parked();
    assert_eq!((wrap(cx), &*indentation(cx)), (Some(true), "2 spaces"));
    open(&other.0, cx);
    assert_eq!(wrap(cx), Some(false), "another folder is open");
    assert_eq!(indentation(cx), "Tab");
}

#[gpui::test]
fn the_settings_tab_lists_finds_and_shows_the_settings_of_each_scope(cx: &mut TestAppContext) {
    use xm_settings::{Kind, PROJECT_FILE, Setting, SettingsRegistry, Value};

    let home = TestFolder::new("settings-tab-user", &["settings.toml"]);
    let folder = TestFolder::new("settings-tab", &["a.txt"]);
    let real = folder.0.canonicalize().unwrap();
    let user_file = home.0.join("settings.toml");
    std::fs::write(&user_file, "editor.tab_size = 2\n").unwrap();
    let mut registry = SettingsRegistry::default();
    xm_editor::register_settings(&mut registry).unwrap();
    let all = registry.all().count() + 1;
    let names = Setting {
        key: "files.hidden_names".into(),
        kind: Kind::List,
        default: Value::List(Vec::new()),
        description: "For a test.".into(),
        per_language: false,
    };
    registry.register(names).unwrap();
    cx.update(|cx| init_settings(registry, Some(user_file.clone()), cx));
    let (workspace, cx) = open_workspace(cx);
    // A plugin's: in a category of its name, named after its id.
    let check = Setting {
        key: "acme.lint.check.on-save".into(),
        kind: Kind::Bool,
        default: Value::Bool(true),
        description: "For a test.".into(),
        per_language: false,
    };
    cx.update(|_, cx| {
        let settings = xm_settings::Settings::global(cx).unwrap();
        let added = settings.update(cx, |it, cx| {
            it.add_plugin("acme.lint", "Lint", vec![check], cx)
        });
        added.unwrap();
    });
    let all = all + 1;
    let click = |selector: &'static str, cx: &mut gpui::VisualTestContext| {
        let bounds = cx.debug_bounds(selector).expect(selector);
        cx.simulate_click(bounds.center(), Modifiers::default());
        cx.run_until_parked();
    };
    let found = |cx: &mut gpui::VisualTestContext| {
        let tab = workspace.read_with(cx, |it, _| it.settings_tab.clone());
        let tab = tab.and_then(|tab| tab.upgrade()).unwrap();
        tab.read_with(cx, |tab, cx| tab.listed(tab.found(cx)))
    };
    let keys = |cx: &mut gpui::VisualTestContext| {
        let rows = found(cx).into_iter();
        rows.map(|row| row.key.to_string()).collect::<Vec<_>>()
    };
    let tab_size = |cx: &mut gpui::VisualTestContext| {
        let row = found(cx).into_iter().find(|row| row.title == "Tab Size");
        let row = row.unwrap();
        let default = row.modified_from.map(|it| it.to_string());
        (row.value.to_string(), default)
    };

    // The tabs, and the one in front.
    let tabs = |cx: &mut gpui::VisualTestContext| {
        let front = workspace.read_with(cx, |workspace, cx| {
            let title = workspace.area.pane.read(cx).active_title();
            title.unwrap().to_string()
        });
        (panes_state(&workspace, cx), front)
    };
    let in_front = |all: &str, front: &str| (format!("[{all}]"), front.to_owned());

    // Once open, the same tab is gone back to.
    cx.simulate_keystrokes("cmd-,");
    assert_eq!(tabs(cx), in_front("Untitled-1,Settings", "Settings"));
    cx.simulate_keystrokes("cmd-n cmd-,");
    let all_tabs = "Untitled-1,Settings,Untitled-2";
    assert_eq!(tabs(cx), in_front(all_tabs, "Settings"));

    let rows = found(cx);
    assert_eq!(rows.len(), all);
    let hidden = rows.last().unwrap();
    assert_eq!(
        (hidden.category.as_ref(), hidden.title.as_ref()),
        ("Files", "Hidden Names")
    );
    assert_eq!(hidden.value, Value::List(Vec::new()));
    assert_eq!(tab_size(cx), ("2".into(), Some("4".into())));
    assert!(
        cx.debug_bounds("setting-modified-editor.tab_size")
            .is_some()
    );
    assert!(
        cx.debug_bounds("setting-modified-editor.font_size")
            .is_none()
    );

    // There is no project to choose until a folder is open.
    assert!(cx.debug_bounds("settings-scope-Project").is_none());
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&real, window, cx).unwrap();
    });
    cx.run_until_parked();
    click("settings-scope-Project", cx);
    assert_eq!(tab_size(cx), ("2".into(), None), "the user's holds there");

    // A category at a time.
    click("settings-category-Files", cx);
    assert_eq!(keys(cx), ["files.hidden_names"]);
    click("settings-category-Lint", cx);
    let plugin = found(cx)
        .into_iter()
        .map(|row| (row.title.to_string(), row.key.to_string()));
    let check = (
        "Check On Save".to_string(),
        "acme.lint.check.on-save".to_string(),
    );
    assert_eq!(plugin.collect::<Vec<_>>(), [check]);
    // Gone with its plugin.
    cx.update(|_, cx| {
        let settings = xm_settings::Settings::global(cx).unwrap();
        settings.update(cx, |it, cx| it.remove_plugin("acme.lint", cx));
    });
    cx.run_until_parked();
    let rows = found(cx);
    assert_eq!(
        rows.len(),
        all - 1,
        "every other setting, as the category is gone"
    );
    assert!(rows.iter().all(|row| row.category != "Lint"));

    // The search has the keyboard. By key, by title and by description, whatever the case;
    // and what it finds shows, though another category was chosen.
    for (query, key) in [
        ("editor.tab_s", "editor.tab_size"),
        ("HEIGHT line", "editor.line_height"),
        ("monospace", "editor.font_family"),
    ] {
        cx.simulate_keystrokes("cmd-a");
        cx.simulate_input(query);
        cx.run_until_parked();
        assert_eq!(keys(cx), [key], "{query}");
    }

    // The project's file is made when it is first opened, and says nothing.
    let file = real.join(PROJECT_FILE);
    click("settings-open-file", cx);
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.lines().all(|line| line.starts_with('#')), "{text}");
    // It takes the place of the new tab, which was not typed in.
    let all_tabs = format!("{},settings.toml", all_tabs.replace(",Untitled-2", ""));
    assert_eq!(tabs(cx), in_front(&all_tabs, "settings.toml"));
    // The user's is there, and stays as it is.
    cx.simulate_keystrokes("cmd-,");
    click("settings-scope-User", cx);
    click("settings-open-file", cx);
    let text = std::fs::read_to_string(&user_file).unwrap();
    assert_eq!(text, "editor.tab_size = 2\n");
}

#[gpui::test]
fn the_settings_files_open_by_command_and_a_projects_only_with_a_folder(cx: &mut TestAppContext) {
    use xm_settings::{PROJECT_FILE, SettingsRegistry};

    let home = TestFolder::new("settings-files-user", &[]);
    let folder = TestFolder::new("settings-files", &["a.txt"]);
    let real = folder.0.canonicalize().unwrap();
    let user_file = home.0.join("settings.toml");
    let file = user_file.clone();
    cx.update(|cx| init_settings(SettingsRegistry::default(), Some(file), cx));
    let (workspace, cx) = open_workspace(cx);
    let available = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        cx.update(|window, cx| {
            [
                window.is_action_available(&OpenSettingsFile, cx),
                window.is_action_available(&OpenProjectSettingsFile, cx),
            ]
        })
    };
    let title = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        workspace.read_with(cx, |it, cx| it.pane().read(cx).active_title().cloned())
    };

    assert_eq!(available(cx), [true, false]);
    cx.dispatch_action(OpenProjectSettingsFile);
    assert_eq!(title(cx).unwrap(), "Untitled-1");
    assert!(!user_file.exists(), "not the user's in its place");
    cx.dispatch_action(OpenSettingsFile);
    assert_eq!(title(cx).unwrap(), "settings.toml");
    assert!(user_file.exists());

    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&real, window, cx).unwrap();
    });
    assert_eq!(available(cx), [true, true]);
    assert!(!real.join(PROJECT_FILE).exists());
    cx.dispatch_action(OpenProjectSettingsFile);
    assert_eq!(title(cx).unwrap(), "settings.toml");
    assert!(real.join(PROJECT_FILE).exists());
}

#[gpui::test]
fn a_setting_is_changed_and_reset_in_the_settings_tab(cx: &mut TestAppContext) {
    use xm_settings::{Kind, PROJECT_FILE, Setting, SettingsRegistry, Value};

    let home = TestFolder::new("settings-change-user", &["settings.toml"]);
    let folder = TestFolder::new("settings-change", &["a.txt"]);
    let real = folder.0.canonicalize().unwrap();
    let files = [home.0.join("settings.toml"), real.join(PROJECT_FILE)];
    std::fs::write(&files[0], "# Mine\nsize = 2 # small\n").unwrap();
    let mut registry = SettingsRegistry::default();
    let choice = Kind::Choice(vec!["lf".into(), "crlf".into()]);
    for (key, kind, default) in [
        ("ending", choice, Value::Text("lf".into())),
        ("font", Kind::Text, Value::Text("Mono".into())),
        ("names", Kind::List, Value::List(vec!["a".into()])),
        ("size", Kind::Integer { min: 1, max: 16 }, Value::Integer(4)),
        ("wrap", Kind::Bool, Value::Bool(false)),
    ] {
        let description = "For a test.".into();
        let key = key.into();
        let setting = Setting {
            key,
            kind,
            default,
            description,
            per_language: false,
        };
        registry.register(setting).unwrap();
    }
    cx.update(|cx| init_settings(registry, Some(files[0].clone()), cx));
    let (workspace, cx) = open_workspace(cx);
    cx.simulate_resize(gpui::size(px(1000.0), px(1400.0)));
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&real, window, cx).unwrap();
        workspace.open_settings(window, cx);
    });
    cx.run_until_parked();
    let click = |selector: &'static str, cx: &mut gpui::VisualTestContext| {
        let bounds = cx.debug_bounds(selector).expect(selector);
        cx.simulate_click(bounds.center(), Modifiers::default());
        cx.run_until_parked();
    };
    // Types in a field in place of what it has, and ends with that key.
    let enter = |field, text: &str, end: &str, cx: &mut gpui::VisualTestContext| {
        click(field, cx);
        cx.simulate_keystrokes("cmd-a backspace");
        cx.simulate_input(text);
        cx.simulate_keystrokes(end);
        cx.run_until_parked();
    };
    let user = || std::fs::read_to_string(&files[0]).unwrap();
    let refused = |cx: &mut gpui::VisualTestContext| {
        let tab = workspace.read_with(cx, |it, _| it.settings_tab.clone());
        tab.unwrap().read_with(cx, |tab, _| tab.refused()).unwrap()
    };

    enter("setting-field-size", "12", "enter", cx);
    assert_eq!(user(), "# Mine\nsize = 12 # small\n");
    click("setting-tick-wrap", cx);
    click("setting-choice-ending-crlf", cx);
    enter("setting-field-names", "{b,c}", "enter", cx);
    enter("setting-field-names", "d", "enter", cx);
    click("setting-remove-names-0", cx);
    let expected = "# Mine\nsize = 12 # small\nwrap = true\nending = \"crlf\"\n\
                    names = [\"{b,c}\", \"d\"]\n";
    assert_eq!(user(), expected);

    // Refused, with nothing written; escape goes back to the value.
    enter("setting-field-size", "99", "enter", cx);
    let reason = "expected a whole number from 1 to 16, found 99";
    assert_eq!(refused(cx), [("size".to_owned(), reason.to_owned())]);
    assert_eq!(user(), expected);
    cx.simulate_keystrokes("escape");
    assert_eq!(refused(cx), []);
    enter("setting-field-size", "3", "escape enter", cx);
    assert_eq!(user(), expected);

    click("setting-reset-size", cx);
    click("setting-reset-names", cx);
    assert_eq!(user(), "# Mine\nwrap = true\nending = \"crlf\"\n");

    // What was typed is for the scope it was typed in, and the next has its own file.
    enter("setting-field-font", "Other", "left", cx);
    click("settings-scope-Project", cx);
    assert!(user().ends_with("font = \"Other\"\n"), "{}", user());
    assert!(!files[1].exists());
    click("setting-tick-wrap", cx);
    let project = std::fs::read_to_string(&files[1]).unwrap();
    assert_eq!(project, "wrap = false\n");
}

#[gpui::test]
fn the_names_of_a_map_are_added_changed_and_removed_in_the_settings_tab(cx: &mut TestAppContext) {
    use xm_settings::{Kind, PROJECT_FILE, Setting, SettingsRegistry, Value};

    let home = TestFolder::new("settings-map-user", &["settings.toml"]);
    let folder = TestFolder::new("settings-map", &["a.txt"]);
    let real = folder.0.canonicalize().unwrap();
    let files = [home.0.join("settings.toml"), real.join(PROJECT_FILE)];
    std::fs::write(&files[0], "# Mine\n").unwrap();
    let mut registry = SettingsRegistry::default();
    let default = [("*.md".to_owned(), Value::Text("view".into()))];
    for (key, lists, default) in [("nests", true, vec![]), ("opens", false, default.to_vec())] {
        let setting = Setting {
            key: key.into(),
            kind: Kind::Map { lists },
            default: Value::Map(default.into_iter().collect()),
            description: "For a test.".into(),
            per_language: false,
        };
        registry.register(setting).unwrap();
    }
    cx.update(|cx| init_settings(registry, Some(files[0].clone()), cx));
    let (workspace, cx) = open_workspace(cx);
    cx.simulate_resize(gpui::size(px(1000.0), px(1400.0)));
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&real, window, cx).unwrap();
        workspace.open_settings(window, cx);
    });
    cx.run_until_parked();
    let click = |selector: &'static str, cx: &mut gpui::VisualTestContext| {
        let bounds = cx.debug_bounds(selector).expect(selector);
        cx.simulate_click(bounds.center(), Modifiers::default());
        cx.run_until_parked();
    };
    let enter = |field, text: &str, cx: &mut gpui::VisualTestContext| {
        click(field, cx);
        cx.simulate_keystrokes("cmd-a backspace");
        cx.simulate_input(text);
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
    };
    let read = |file: usize| std::fs::read_to_string(&files[file]).unwrap();
    // The names with a cross: the test's bounds of what is drawn no more are kept.
    let own = |cx: &mut gpui::VisualTestContext| {
        let tab = workspace.read_with(cx, |it, _| it.settings_tab.clone());
        tab.unwrap()
            .read_with(cx, |tab, cx| tab.own_names("opens", cx))
            .unwrap()
    };

    // What the default has is shown, with no cross: it is in no file.
    assert!(cx.debug_bounds("setting-entry-opens-*.md").is_some());
    assert!(cx.debug_bounds("setting-remove-opens-*.md").is_none());
    assert!(cx.debug_bounds("setting-reset-opens").is_none());

    enter("setting-field-opens", "*.png = image", cx);
    enter("setting-field-opens", " *.md=text ", cx);
    enter(
        "setting-field-nests",
        "*.dart = $1.g.dart, $1.part.dart",
        cx,
    );
    let expected = "# Mine\n\nopens = { \"*.png\" = \"image\", \"*.md\" = \"text\" }\n\
                    nests = { \"*.dart\" = [\"$1.g.dart\", \"$1.part.dart\"] }\n";
    assert_eq!(read(0), expected);
    // Changed by its name, and removed.
    enter("setting-field-opens", "*.png = viewer", cx);
    click("setting-remove-opens-*.md", cx);
    assert_eq!(
        read(0),
        expected.replace("\"image\", \"*.md\" = \"text\"", "\"viewer\"")
    );
    assert_eq!(own(cx), ["*.png"], "*.md is the default's again");

    // Not a name and a value: told, and nothing written.
    enter("setting-field-opens", "nothing", cx);
    let tab = workspace.read_with(cx, |it, _| it.settings_tab.clone());
    let refused = tab.unwrap().read_with(cx, |tab, _| tab.refused()).unwrap();
    let reason = "write it as name = value".to_owned();
    assert_eq!(refused, [("opens".to_owned(), reason)]);
    cx.simulate_keystrokes("escape");

    // In the project the user's names are shown, and only its own can be removed there.
    click("settings-scope-Project", cx);
    assert_eq!(own(cx), [""; 0]);
    enter("setting-field-opens", "a = b", cx);
    assert_eq!(read(1), "opens = { a = \"b\" }\n");
    assert_eq!(own(cx), ["a"]);
    click("setting-remove-opens-a", cx);
    assert_eq!(read(1), "opens = {}\n");
    click("setting-reset-opens", cx);
    assert_eq!(read(1), "");
    click("settings-scope-User", cx);
    click("setting-reset-nests", cx);
    assert!(!read(0).contains("nests"));
}

#[gpui::test]
fn the_files_of_a_language_have_the_indentation_set_for_it(cx: &mut TestAppContext) {
    use xm_settings::{PROJECT_FILE, READ_INTERVAL, SettingsRegistry};

    let folder = TestFolder::new("language-indentation", &["a.card", "b.txt", PROJECT_FILE]);
    let real = folder.0.canonicalize().unwrap();
    let text = "deck\n    card\n";
    std::fs::write(real.join("a.card"), text).unwrap();
    std::fs::write(real.join("b.txt"), text).unwrap();
    let mut registry = SettingsRegistry::default();
    xm_editor::register_settings(&mut registry).unwrap();
    cx.update(|cx| init_settings(registry, None, cx));
    let (workspace, cx) = open_workspace(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&real, window, cx).unwrap();
    });
    // What the status bar says with this file in front.
    let status = |file: &str, cx: &mut gpui::VisualTestContext| {
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_file(real.join(file), window, cx);
        });
        cx.run_until_parked();
        workspace.read_with(cx, |workspace, cx| {
            workspace.indentation_status(cx).unwrap().to_string()
        })
    };
    let set = |text: &str, cx: &mut gpui::VisualTestContext| {
        std::fs::write(real.join(PROJECT_FILE), text).unwrap();
        cx.executor().advance_clock(READ_INTERVAL);
        cx.run_until_parked();
    };
    set(
        "languages.cards.editor = { insert_spaces = true, tab_size = 2 }\n",
        cx,
    );
    // Nobody knows the language yet: the plugin that does comes later.
    assert_eq!(status("a.card", cx), "4 spaces");
    cx.update(|_, cx| {
        let registry = cx.default_global::<LanguageIdRegistry>();
        registry.register("cards", "cards", |name| {
            name.ends_with(".card").then_some(5)
        });
    });
    cx.run_until_parked();
    assert_eq!(status("a.card", cx), "2 spaces");
    assert_eq!(status("b.txt", cx), "4 spaces");
    // Followed while the file is open, and the text stays.
    set("languages.cards.editor.insert_spaces = false\n", cx);
    assert_eq!(status("a.card", cx), "Tab");
    let editor = workspace.read_with(cx, |workspace, cx| {
        let view = workspace.area.pane.read(cx).active_view().unwrap().clone();
        view.downcast::<Editor>().unwrap()
    });
    assert_eq!(editor.read_with(cx, |it, _| it.buffer().text()), text);
    set("", cx);
    assert_eq!(status("a.card", cx), "4 spaces");
}

#[gpui::test]
fn the_indentation_of_a_language_is_chosen_in_the_status_bar(cx: &mut TestAppContext) {
    use xm_settings::{PROJECT_FILE, SettingsRegistry};
    use xm_text::Indentation;

    let home = TestFolder::new("indentation-popup-user", &["settings.toml"]);
    let user = home.0.join("settings.toml");
    std::fs::write(&user, "# Mine\n[languages.other.editor]\ntab_size = 3\n").unwrap();
    let folder = TestFolder::new("indentation-popup", &["a.card", "b.card", "c.txt"]);
    let real = folder.0.canonicalize().unwrap();
    let text = "deck\n   card\n";
    for file in ["a.card", "b.card", "c.txt"] {
        std::fs::write(real.join(file), text).unwrap();
    }
    let mut registry = SettingsRegistry::default();
    xm_editor::register_settings(&mut registry).unwrap();
    cx.update(|cx| {
        init_settings(registry, Some(user.clone()), cx);
        let registry = cx.default_global::<LanguageIdRegistry>();
        registry.register("cards", "cards", |name| {
            name.ends_with(".card").then_some(5)
        });
    });
    let (workspace, cx) = open_workspace(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&real, window, cx).unwrap();
        for file in ["c.txt", "b.card", "a.card"] {
            workspace.open_file(real.join(file), window, cx);
        }
    });
    cx.run_until_parked();
    let click = |selector: &'static str, cx: &mut gpui::VisualTestContext| {
        let bounds = cx.debug_bounds(selector).expect(selector);
        cx.simulate_click(bounds.center(), Modifiers::default());
        cx.run_until_parked();
    };
    let is_open = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |it, _| it.status_popup.is_some())
    };
    let choices = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |it, cx| it.indentation_choices(cx))
    };
    let status = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |it, cx| it.indentation_status(cx).unwrap().to_string())
    };
    let read = |file: &std::path::Path| std::fs::read_to_string(file).unwrap();

    // What the file has is there to be ticked, also if it is not a usual one.
    let shown = choices(cx).unwrap();
    assert_eq!((shown.language_name.as_ref(), shown.tab_size), ("cards", 4));
    assert_eq!(shown.current, Indentation::Spaces(3));
    let mut all = [2, 3, 4, 8].map(Indentation::Spaces).to_vec();
    all.push(Indentation::Tab);
    assert_eq!(shown.all(), all);

    click("indentation", cx);
    assert!(is_open(cx));
    cx.simulate_keystrokes("escape");
    assert!(!is_open(cx));
    click("indentation", cx);
    cx.simulate_click(gpui::point(px(300.0), px(200.0)), Modifiers::default());
    assert!(!is_open(cx));

    click("indentation", cx);
    click("indentation-8", cx);
    assert!(!is_open(cx));
    let expected = "# Mine\n[languages.other.editor]\ntab_size = 3\n\n\
                    [languages.cards.editor]\ntab_size = 8\ninsert_spaces = true\n";
    assert_eq!(read(&user), expected);
    assert_eq!(status(cx), "8 spaces");
    // The keyboard is back in the file, which is as it was.
    cx.simulate_keystrokes("cmd-a right tab");
    let editor = workspace.read_with(cx, |it, cx| it.active_editor(cx).unwrap());
    let now = editor.read_with(cx, |it, _| it.buffer().text());
    assert_eq!(now, format!("{text}        "));

    // The other file of the language too. A tab is as wide as a level was.
    let go_to = |file: &str, cx: &mut gpui::VisualTestContext| {
        workspace.update_in(cx, |it, window, cx| {
            it.open_file(real.join(file), window, cx);
        });
        cx.run_until_parked();
    };
    go_to("b.card", cx);
    assert_eq!(status(cx), "8 spaces");
    click("indentation", cx);
    click("indentation-tab", cx);
    assert_eq!(status(cx), "Tab");
    assert_eq!(choices(cx).unwrap().tab_size, 8);
    assert_eq!(read(&user), expected.replace("true", "false"));

    // Where the project says it for the language, it is the project's that changes.
    let project = real.join(PROJECT_FILE);
    std::fs::create_dir_all(project.parent().unwrap()).unwrap();
    std::fs::write(&project, "languages.cards.editor.tab_size = 2\n").unwrap();
    cx.executor().advance_clock(xm_settings::READ_INTERVAL);
    cx.run_until_parked();
    click("indentation", cx);
    click("indentation-4", cx);
    assert_eq!(status(cx), "4 spaces");
    let expected = "languages.cards.editor.tab_size = 4\n\
                    languages.cards.editor.insert_spaces = true\n";
    assert_eq!(read(&project), expected);

    // What cannot be written is told.
    std::fs::write(&project, "languages = \n").unwrap();
    click("indentation", cx);
    click("indentation-2", cx);
    assert_eq!(read(&project), "languages = \n");
    let told = cx.update(|_, cx| NotificationCenter::global(cx).read(cx).shown().count());
    assert!(told > 0);

    // Of no language there is nothing to choose, only the settings for all.
    go_to("c.txt", cx);
    assert_eq!(choices(cx), None);
    click("indentation", cx);
    click("indentation-configure", cx);
    let tab = workspace.read_with(cx, |it, _| it.settings_tab.clone());
    let tab = tab.unwrap().upgrade().unwrap();
    let keys = tab.read_with(cx, |tab, cx| {
        let rows = tab.listed(tab.found(cx)).into_iter();
        rows.map(|row| row.key.to_string()).collect::<Vec<_>>()
    });
    assert_eq!(keys, ["editor.insert_spaces", "editor.tab_size"]);
}

#[gpui::test]
fn tabs_are_dragged_along_their_tab_bar_to_another_pane_and_to_an_edge(cx: &mut TestAppContext) {
    let folder = TestFolder::new("drag-tabs", &["a.txt", "b.txt", "c.txt"]);
    let root = std::fs::canonicalize(&folder.0).unwrap();
    let (workspace, cx) = open_new_window(cx);
    for name in ["a.txt", "b.txt", "c.txt"] {
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_file(root.join(name), window, cx)
        });
    }
    cx.simulate_input("draft");
    // The tabs of each pane, the active one in brackets, with a dot if it has changes; the
    // pane in use last.
    let state = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        workspace.read_with(cx, |workspace, cx| {
            let order = workspace.area.group.panes();
            let panes = order.iter().map(|id| {
                let pane = workspace
                    .area
                    .panes
                    .iter()
                    .find(|pane| pane.entity_id() == *id);
                let pane = pane.unwrap().read(cx);
                let tab = |index: usize| {
                    let title = pane.title(index).unwrap().replace(".txt", "");
                    let dot = if pane.is_tab_modified(index) { "*" } else { "" };
                    match pane.active_index() == Some(index) {
                        true => format!("[{title}{dot}]"),
                        false => format!("{title}{dot}"),
                    }
                };
                let tabs: Vec<_> = (0..pane.tab_count()).map(tab).collect();
                tabs.join(" ")
            });
            let active = order
                .iter()
                .position(|id| *id == workspace.area.pane.entity_id());
            format!(
                "{} @{}",
                panes.collect::<Vec<_>>().join(" | "),
                active.unwrap()
            )
        })
    };
    let tab = |name: &str, cx: &mut gpui::VisualTestContext| {
        let selector: &'static str = format!("tab-{name}.txt").leak();
        cx.debug_bounds(selector).unwrap()
    };
    // A place in the editor area, as fractions of its width and height.
    let at = |x: f32, y: f32, cx: &mut gpui::VisualTestContext| {
        let area = workspace.read_with(cx, |workspace, _| workspace.area.bounds);
        let size = area.size;
        area.origin + point(size.width * x, size.height * y)
    };
    let none = Modifiers::default();
    let pick = |name: &str, cx: &mut gpui::VisualTestContext| {
        let start = tab(name, cx).center();
        cx.simulate_mouse_down(start, MouseButton::Left, none);
        cx.simulate_mouse_move(start + point(px(10.0), px(0.0)), MouseButton::Left, none);
    };
    let carry = |to: gpui::Point<Pixels>, cx: &mut gpui::VisualTestContext| {
        cx.simulate_mouse_move(to, MouseButton::Left, none);
        cx.run_until_parked();
    };
    let release = |to: gpui::Point<Pixels>, cx: &mut gpui::VisualTestContext| {
        cx.simulate_mouse_up(to, MouseButton::Left, none);
        cx.run_until_parked();
    };
    let view_of_c = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, cx| {
            let file = workspace
                .open_files
                .iter()
                .find(|file| file.path.ends_with("c.txt"));
            let view = file.unwrap().views[0];
            assert!(workspace.editor_of(view, cx).is_some());
            view
        })
    };
    let dropped = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, _| workspace.area.drop.map(|drop| drop.side))
    };
    assert_eq!(state(cx), "a b [c*] @0");
    let view = view_of_c(cx);

    // Along the tab bar: before the tab whose first half the pointer is over, after it
    // over its second half; a line says where.
    pick("c", cx);
    let to = tab("a", cx).origin + point(px(3.0), px(10.0));
    carry(to, cx);
    assert!(cx.debug_bounds("tab-drop-0").is_some());
    release(to, cx);
    assert_eq!(state(cx), "[c*] a b @0");
    pick("c", cx);
    let to = tab("b", cx).center() + point(px(6.0), px(0.0));
    carry(to, cx);
    assert!(cx.debug_bounds("tab-drop-3").is_some());
    release(to, cx);
    assert_eq!(state(cx), "a b [c*] @0");
    // Where it is already, and in the middle of its own pane: as it was.
    pick("b", cx);
    let to = tab("b", cx).center() + point(px(6.0), px(0.0));
    carry(to, cx);
    release(to, cx);
    assert_eq!(state(cx), "a [b] c* @0");
    pick("b", cx);
    carry(at(0.5, 0.5, cx), cx);
    assert_eq!(dropped(cx), None);
    release(at(0.5, 0.5, cx), cx);
    assert_eq!(state(cx), "a [b] c* @0");

    // To an edge, also with one pane: a new pane on that side, with the same tab.
    pick("c", cx);
    carry(at(0.9, 0.5, cx), cx);
    assert_eq!(dropped(cx), Some(Some(Direction::Right)));
    release(at(0.9, 0.5, cx), cx);
    assert_eq!(state(cx), "a [b] | [c*] @1");
    assert_eq!(view_of_c(cx), view);
    cx.simulate_input("!");
    let text = workspace.read_with(cx, |workspace, cx| {
        let editor = workspace.editor_of(view, cx).unwrap();
        editor.read(cx).document().read(cx).buffer().text()
    });
    assert!(
        text.starts_with("draft!"),
        "the keyboard went with it: {text}"
    );
    // The only tab of a pane, to an edge of that pane: as it is.
    pick("c", cx);
    carry(at(0.75, 0.95, cx), cx);
    assert_eq!(dropped(cx), None);
    release(at(0.75, 0.95, cx), cx);
    assert_eq!(state(cx), "a [b] | [c*] @1");

    // To the middle of another pane: at its end. To its tabs: where the line is.
    pick("b", cx);
    carry(at(0.75, 0.5, cx), cx);
    assert_eq!(dropped(cx), Some(None));
    release(at(0.75, 0.5, cx), cx);
    assert_eq!(state(cx), "[a] | c* [b] @1");
    // The last tab of a pane: the pane goes with it.
    pick("a", cx);
    let to = tab("b", cx).origin + point(px(3.0), px(10.0));
    carry(to, cx);
    assert!(cx.debug_bounds("tab-drop-1").is_some());
    assert_eq!(dropped(cx), None);
    release(to, cx);
    assert_eq!(state(cx), "c* [a] b @0");

    // Dropped where no tab goes: nothing changes.
    pick("a", cx);
    let outside = point(px(20.0), px(300.0));
    carry(outside, cx);
    release(outside, cx);
    assert_eq!(state(cx), "c* [a] b @0");
}

#[gpui::test]
fn a_tab_moves_to_a_window_of_its_own_that_belongs_to_the_same_workspace(cx: &mut TestAppContext) {
    let folder = TestFolder::new("detached", &["a.txt", "b.txt"]);
    let root = std::fs::canonicalize(&folder.0).unwrap();
    let (workspace, main) = open_new_window(cx);
    let main_window = main.update(|window, _| window.window_handle());
    for name in ["a.txt", "b.txt"] {
        workspace.update_in(main, |workspace, window, cx| {
            workspace.open_file(root.join(name), window, cx)
        });
    }
    main.simulate_input("one");
    let mut main = gpui::VisualTestContext::from_window(main_window, main);
    let view_of = |name: &str, cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, _| {
            let file = workspace
                .open_files
                .iter()
                .find(|file| file.path.ends_with(name));
            file.map(|file| file.views[0])
        })
    };
    let text = |name: &str, cx: &mut gpui::VisualTestContext| {
        let view = view_of(name, cx).unwrap();
        workspace.read_with(cx, |workspace, cx| {
            let editor = workspace.editor_of(view, cx).unwrap();
            editor.read(cx).document().read(cx).buffer().text()
        })
    };
    // The tabs of the main window, then of each detached one; a dot for unsaved changes.
    let state = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        workspace.read_with(cx, |workspace, cx| {
            let mut areas: Vec<_> = workspace.areas().collect();
            areas.sort_by_key(|area| area.detached);
            let tabs = |area: &&EditorArea| {
                let pane = area.pane.read(cx);
                let tab = |index: usize| {
                    let dot = if pane.is_tab_modified(index) { "*" } else { "" };
                    format!("{}{dot}", pane.title(index).unwrap().replace(".txt", ""))
                };
                (0..pane.tab_count()).map(tab).collect::<Vec<_>>().join(" ")
            };
            let all = areas.iter().map(tabs).collect::<Vec<_>>().join(" | ");
            let used = if workspace.area.detached {
                "detached"
            } else {
                "main"
            };
            format!("{all} in {used}")
        })
    };
    // The window opened last, which is the detached one.
    let detached = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        let window = cx.update(|_, cx| *cx.windows().last().unwrap());
        assert!(window != main_window);
        gpui::VisualTestContext::from_window(window, cx)
    };
    let windows = |cx: &mut gpui::VisualTestContext| cx.update(|_, cx| cx.windows().len());
    assert_eq!(state(&mut main), "a b* in main");
    let view = view_of("b.txt", &mut main);

    // The active tab goes to a window that draws its pane and no dock; the same view.
    main.dispatch_action(MoveTabToNewWindow);
    let mut other = detached(&mut main);
    assert_eq!(state(&mut other), "a | b* in detached");
    assert_eq!(view_of("b.txt", &mut other), view);
    assert!(other.debug_bounds("tab-b.txt").is_some());
    assert!(other.debug_bounds("rail-explorer").is_none());
    // The keyboard is there: typing, the editor's commands, Save.
    other.simulate_input("!");
    assert_eq!(text("b.txt", &mut other), "one!");
    other.simulate_keystrokes("cmd-z");
    assert_eq!(text("b.txt", &mut other), "");
    other.simulate_input("one");
    other.simulate_keystrokes("cmd-s");
    other.run_until_parked();
    assert_eq!(std::fs::read_to_string(root.join("b.txt")).unwrap(), "one");
    assert_eq!(state(&mut other), "a | b in detached");

    // The main window types in its own pane once it is pressed in, and back.
    let middle = |cx: &mut gpui::VisualTestContext| {
        let size = cx.update(|window, _| window.viewport_size());
        point(size.width * 0.6, size.height * 0.4)
    };
    let at = middle(&mut main);
    main.simulate_click(at, Modifiers::default());
    main.simulate_input("A");
    assert_eq!(state(&mut main), "a* | b in main");
    assert_eq!(
        (text("a.txt", &mut main), text("b.txt", &mut main)),
        ("A".into(), "one".into())
    );
    let at = middle(&mut other);
    other.simulate_click(at, Modifiers::default());
    other.simulate_input("B");
    assert_eq!(state(&mut other), "a* | b* in detached");

    // One document for a file in both windows: opened in the main one beside the detached.
    workspace.update_in(&mut main, |workspace, window, cx| {
        let main_pane = workspace.main_area().pane.clone();
        workspace.activate_pane(&main_pane, cx);
        workspace.split_active_tab(Direction::Right, window, cx);
    });
    main.run_until_parked();
    main.simulate_input("x");
    main.dispatch_action(MoveTabToNewWindow);
    let mut third = detached(&mut main);
    assert_eq!(windows(&mut main), 3);
    third.simulate_input("y");
    let a = text("a.txt", &mut third);
    assert!(a.contains('x') && a.contains('y') && a.contains('A'), "{a}");
    let of_a = view_of("a.txt", &mut third).unwrap();
    let editors = workspace.read_with(&third, |workspace, cx| {
        let editor = workspace.editor_of(of_a, cx).unwrap();
        let document = editor.read(cx).document().clone();
        workspace.editors_of_document(&document, cx).len()
    });
    assert_eq!(editors, 2, "the two tabs of a.txt show one document");

    // New Tab and Close Tab stay in the window; it closes with its last tab, and the
    // user is back in the main one. A changed tab that is alone with its text asks there.
    third.simulate_keystrokes("cmd-n");
    third.run_until_parked();
    third.simulate_input("new");
    let count = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, _| workspace.detached_window_count())
    };
    assert_eq!(count(&mut third), 2);
    third.simulate_keystrokes("cmd-w");
    third.run_until_parked();
    assert!(third.has_pending_prompt());
    third.simulate_prompt_answer("Don't Save");
    third.run_until_parked();
    // The tab of a.txt is left: the same text is in the main window, so nothing is asked.
    third.simulate_keystrokes("cmd-w");
    third.run_until_parked();
    assert!(!main.has_pending_prompt());
    assert_eq!((count(&mut main), windows(&mut main)), (1, 2));
    assert!(state(&mut main).ends_with("in main"));

    // Closing a detached window asks about its changes, as closing its tabs does.
    assert!(!other.simulate_close());
    other.run_until_parked();
    other.simulate_prompt_answer("Cancel");
    other.run_until_parked();
    assert_eq!((count(&mut main), windows(&mut main)), (1, 2));
    assert!(!other.simulate_close());
    other.run_until_parked();
    other.simulate_prompt_answer("Don't Save");
    other.run_until_parked();
    assert_eq!((count(&mut main), windows(&mut main)), (0, 1));
    assert_eq!(state(&mut main), "a* in main");

    // Closing the main window asks about what is in the detached one, then closes both.
    main.dispatch_action(MoveTabToNewWindow);
    let mut last = detached(&mut main);
    assert_eq!(state(&mut last), " | a* in detached");
    let closes = main.update(|window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.window_should_close(window, cx)
        })
    });
    assert!(!closes);
    main.run_until_parked();
    while main.has_pending_prompt() {
        main.simulate_prompt_answer("Don't Save");
        main.run_until_parked();
    }
    cx.run_until_parked();
    assert_eq!(cx.update(|cx| cx.windows().len()), 0);
}

#[gpui::test]
fn a_detached_window_splits_its_area_and_has_tabs_dragged_inside_it(cx: &mut TestAppContext) {
    let folder = TestFolder::new("detached-splits", &["a.txt", "c.txt", "d.txt", "e.txt"]);
    let root = std::fs::canonicalize(&folder.0).unwrap();
    let (workspace, main) = open_new_window(cx);
    let main_window = main.update(|window, _| window.window_handle());
    for name in ["a.txt", "c.txt"] {
        workspace.update_in(main, |workspace, window, cx| {
            workspace.open_file(root.join(name), window, cx)
        });
    }
    main.dispatch_action(MoveTabToNewWindow);
    main.run_until_parked();
    let mut main = gpui::VisualTestContext::from_window(main_window, main);
    let window = main.update(|_, cx| *cx.windows().last().unwrap());
    let mut other = gpui::VisualTestContext::from_window(window, &main);
    for name in ["d.txt", "e.txt"] {
        workspace.update_in(&mut other, |workspace, window, cx| {
            workspace.open_file(root.join(name), window, cx)
        });
    }
    // The panes of the main window, then of the detached one, as their groups have them;
    // the active tab of the pane in use in brackets.
    let state = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        workspace.read_with(cx, |workspace, cx| {
            let mut areas: Vec<_> = workspace.areas().collect();
            areas.sort_by_key(|area| area.detached);
            let of_area = |area: &&EditorArea| {
                let panes = area.group.panes().into_iter().map(|id| {
                    let pane = area.panes.iter().find(|pane| pane.entity_id() == id);
                    let pane = pane.unwrap();
                    let used = *pane == workspace.area.pane;
                    let pane = pane.read(cx);
                    let tab = |index: usize| {
                        let title = pane.title(index).unwrap().replace(".txt", "");
                        match used && pane.active_index() == Some(index) {
                            true => format!("[{title}]"),
                            false => title,
                        }
                    };
                    (0..pane.tab_count()).map(tab).collect::<Vec<_>>().join(" ")
                });
                panes.collect::<Vec<_>>().join(" | ")
            };
            areas.iter().map(of_area).collect::<Vec<_>>().join(" / ")
        })
    };
    assert_eq!(state(&mut other), "a / c d [e]");
    let none = Modifiers::default();
    let tab = |name: &str, cx: &mut gpui::VisualTestContext| {
        let selector: &'static str = format!("tab-{name}.txt").leak();
        cx.debug_bounds(selector).unwrap()
    };
    let at = |x: f32, y: f32, cx: &mut gpui::VisualTestContext| {
        let size = cx.update(|window, _| window.viewport_size());
        point(size.width * x, size.height * y)
    };
    let drag = |name: &str, to: gpui::Point<Pixels>, cx: &mut gpui::VisualTestContext| {
        let start = tab(name, cx).center();
        cx.simulate_mouse_down(start, MouseButton::Left, none);
        cx.simulate_mouse_move(start + point(px(10.0), px(0.0)), MouseButton::Left, none);
        cx.simulate_mouse_move(to, MouseButton::Left, none);
        cx.run_until_parked();
        cx.simulate_mouse_up(to, MouseButton::Left, none);
        cx.run_until_parked();
    };

    // Along its tab bar, and to an edge: the split is in the detached window.
    let to = tab("c", &mut other).origin + point(px(3.0), px(10.0));
    drag("e", to, &mut other);
    assert_eq!(state(&mut other), "a / [e] c d");
    let to = at(0.9, 0.5, &mut other);
    drag("d", to, &mut other);
    assert_eq!(state(&mut other), "a / e c | [d]");
    assert!(main.debug_bounds("tab-d.txt").is_none());

    // Its divider is dragged, and not that of the main window, which has none.
    let ratio = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, _| {
            let area = workspace.areas().find(|area| area.detached).unwrap();
            area.group.dividers()[0].ratio
        })
    };
    assert!((ratio(&mut other) - 0.5).abs() < 0.001);
    let (from, to) = (at(0.5, 0.5, &mut other), at(0.7, 0.5, &mut other));
    other.simulate_mouse_down(from, MouseButton::Left, none);
    other.simulate_mouse_move(to, MouseButton::Left, none);
    other.simulate_mouse_up(to, MouseButton::Left, none);
    assert!(
        (ratio(&mut other) - 0.7).abs() < 0.01,
        "{}",
        ratio(&mut other)
    );

    // The commands between panes stay in the window; Split Right splits it too.
    other.dispatch_action(FocusNextPane);
    assert_eq!(state(&mut other), "a / e [c] | d");
    other.dispatch_action(MoveTabToNextPane);
    assert_eq!(state(&mut other), "a / e | d [c]");
    other.dispatch_action(SplitDown);
    assert_eq!(state(&mut other), "a / e | d c | [c]");
    other.simulate_keystrokes("cmd-w");
    assert_eq!(state(&mut other), "a / e | d [c]");

    // To the middle of another pane; a pane left empty goes, the window stays.
    let to = at(0.85, 0.5, &mut other);
    drag("e", to, &mut other);
    assert_eq!(state(&mut other), "a / d c [e]");
    assert_eq!(other.update(|_, cx| cx.windows().len()), 2);
    // Its last tab gone, the window goes.
    for _ in 0..3 {
        other.simulate_keystrokes("cmd-w");
        other.run_until_parked();
    }
    assert_eq!(state(&mut main), "[a]");
    assert_eq!(main.update(|_, cx| cx.windows().len()), 1);
}

#[gpui::test]
fn a_detached_window_has_the_palette_a_title_bar_and_its_window_commands(cx: &mut TestAppContext) {
    let folder = TestFolder::new("detached-palette", &["a.txt", "b.txt", "c.txt"]);
    let root = std::fs::canonicalize(&folder.0).unwrap();
    let (workspace, main) = open_new_window(cx);
    let main_window = main.update(|window, _| window.window_handle());
    workspace.update_in(main, |workspace, window, cx| {
        workspace.open_folder(&root, window, cx).unwrap();
        for name in ["a.txt", "b.txt"] {
            workspace.open_file(root.join(name), window, cx);
        }
    });
    main.dispatch_action(MoveTabToNewWindow);
    main.run_until_parked();
    let mut main = gpui::VisualTestContext::from_window(main_window, main);
    let window = main.update(|_, cx| *cx.windows().last().unwrap());
    let mut other = gpui::VisualTestContext::from_window(window, &main);
    let panes = |detached: bool, cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        workspace.read_with(cx, |workspace, cx| {
            let area = workspace.areas().find(|area| area.detached == detached);
            let panes = area.unwrap().panes.iter();
            let titles = |pane: &Entity<Pane>| {
                let pane = pane.read(cx);
                let titles = (0..pane.tab_count()).map(|index| pane.title(index).unwrap());
                titles
                    .map(|title| title.to_string())
                    .collect::<Vec<_>>()
                    .join(" ")
            };
            panes.map(titles).collect::<Vec<_>>().join(" | ")
        })
    };
    let open = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, _| {
            (
                workspace.command_palette.is_some(),
                workspace.file_finder.is_some(),
            )
        })
    };

    // Its own strip, with the title of its tab, which the system is told too.
    assert!(other.debug_bounds("detached-title").is_some());
    assert!(main.debug_bounds("detached-title").is_none());
    assert_eq!(other.window_title().as_deref(), Some("b.txt"));

    // The palette opens in the window it is asked from, and what is chosen is done there.
    other.simulate_keystrokes("cmd-shift-p");
    other.run_until_parked();
    assert_eq!(open(&mut other), (true, false));
    assert!(other.debug_bounds("palette").is_some());
    main.update(|window, _| window.refresh());
    main.run_until_parked();
    assert!(main.debug_bounds("palette").is_none());
    other.simulate_input("split down");
    other.simulate_keystrokes("enter");
    assert_eq!(panes(true, &mut other), "b.txt | b.txt");
    assert_eq!(panes(false, &mut other), "a.txt");
    assert_eq!(open(&mut other), (false, false));
    // Go to File too: the file opens beside the tab the user is in.
    other.simulate_keystrokes("cmd-shift-o");
    other.run_until_parked();
    assert_eq!(open(&mut other), (false, true));
    assert!(other.debug_bounds("palette").is_some());
    other.simulate_input("c.txt");
    other.run_until_parked();
    other.simulate_keystrokes("enter");
    assert_eq!(panes(true, &mut other), "b.txt | b.txt c.txt");
    assert_eq!(other.window_title().as_deref(), Some("c.txt"));

    // Going to another window closes what was being chosen.
    other.simulate_keystrokes("cmd-shift-p");
    other.run_until_parked();
    assert_eq!(open(&mut other), (true, false));
    let size = main.update(|window, _| window.viewport_size());
    main.simulate_click(
        point(size.width * 0.6, size.height * 0.4),
        Modifiers::default(),
    );
    main.run_until_parked();
    assert_eq!(open(&mut main), (false, false));
    // And the palette opens in the main window, where it was.
    main.simulate_keystrokes("cmd-shift-p");
    main.run_until_parked();
    assert!(main.debug_bounds("palette").is_some());
    main.simulate_keystrokes("escape");

    // Close Window closes the detached one, with its tabs, and not the main one.
    let at = other.debug_bounds("tab-c.txt").unwrap().center();
    other.simulate_click(at, Modifiers::default());
    other.dispatch_action(CloseWindow);
    other.run_until_parked();
    main.run_until_parked();
    assert_eq!(main.update(|_, cx| cx.windows().len()), 1);
    assert_eq!(panes(false, &mut main), "a.txt");
    workspace.read_with(&main, |workspace, _| {
        assert_eq!(workspace.detached_window_count(), 0)
    });
}

#[gpui::test]
fn a_detached_window_lists_what_can_be_done_there_and_is_asked_about_its_own_tabs(
    cx: &mut TestAppContext,
) {
    let folder = TestFolder::new("detached-asks", &["a.txt", "b.txt"]);
    let root = std::fs::canonicalize(&folder.0).unwrap();
    let (workspace, main) = open_new_window(cx);
    let main_window = main.update(|window, _| window.window_handle());
    for name in ["a.txt", "b.txt"] {
        workspace.update_in(main, |workspace, window, cx| {
            workspace.open_file(root.join(name), window, cx)
        });
    }
    // The titles the palette lists, opened with its key and closed again.
    let listed = |cx: &mut gpui::VisualTestContext| {
        cx.simulate_keystrokes("cmd-shift-p");
        cx.run_until_parked();
        let rows = workspace.read_with(cx, |workspace, cx| {
            let (palette, _) = workspace.command_palette.as_ref().unwrap();
            let rows = palette.read(cx).rows().map(ToString::to_string);
            rows.collect::<Vec<_>>()
        });
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        rows
    };
    let all = listed(main);
    main.dispatch_action(MoveTabToNewWindow);
    main.run_until_parked();
    let mut main = gpui::VisualTestContext::from_window(main_window, main);
    let other_window = main.update(|_, cx| *cx.windows().last().unwrap());
    let mut other = gpui::VisualTestContext::from_window(other_window, &main);
    other.simulate_input("changed");

    // What the main window alone does is not listed in the detached one; what its tabs,
    // its window and the application do is.
    let there = listed(&mut other);
    let has = |rows: &[String], title: &str| rows.iter().any(|row| row == title);
    for title in [
        "Toggle Side Bar",
        "Toggle Panel",
        "Find in Files",
        "Open Folder...",
    ] {
        assert!(has(&all, title), "{title} is a command: {all:?}");
        assert!(!has(&there, title), "{title} in a detached window");
    }
    for title in [
        "Save",
        "Split Right",
        "Close Window",
        "Go to File...",
        "Toggle Light/Dark Theme",
    ] {
        assert!(has(&there, title), "{title} is missing: {there:?}");
    }
    // The main window lists what it did.
    let at = main.debug_bounds("tab-a.txt").unwrap().center();
    main.simulate_click(at, Modifiers::default());
    assert_eq!(listed(&mut main), all);

    // Closing the main window asks about the detached tab in the window that tab is in.
    let asked_in = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, _| workspace.asked_in)
    };
    assert!(asked_in(&mut main).is_none());
    let closes = main.update(|window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.window_should_close(window, cx)
        })
    });
    main.run_until_parked();
    assert!(!closes && main.has_pending_prompt());
    assert!(asked_in(&mut main) == Some(other_window));
    main.simulate_prompt_answer("Cancel");
    main.run_until_parked();
    assert_eq!(main.update(|_, cx| cx.windows().len()), 2);
    // And about a tab of its own, in itself.
    main.simulate_click(at, Modifiers::default());
    main.simulate_input("too");
    main.simulate_keystrokes("cmd-w");
    main.run_until_parked();
    assert!(asked_in(&mut main) == Some(main_window));
    main.simulate_prompt_answer("Don't Save");
    main.run_until_parked();
}

#[gpui::test]
fn a_tab_is_dragged_to_another_window_and_out_of_every_window(cx: &mut TestAppContext) {
    let folder = TestFolder::new("drag-across", &["a.txt", "b.txt", "c.txt"]);
    let root = std::fs::canonicalize(&folder.0).unwrap();
    let (workspace, main) = open_new_window(cx);
    let main_window = main.update(|window, _| window.window_handle());
    for name in ["a.txt", "b.txt", "c.txt"] {
        workspace.update_in(main, |workspace, window, cx| {
            workspace.open_file(root.join(name), window, cx)
        });
    }
    main.dispatch_action(MoveTabToNewWindow);
    main.run_until_parked();
    let mut main = gpui::VisualTestContext::from_window(main_window, main);
    let other_window = main.update(|_, cx| *cx.windows().last().unwrap());
    let mut other = gpui::VisualTestContext::from_window(other_window, &main);
    // The main window is the smaller one, so each has a part the other does not cover.
    main.simulate_resize(gpui::size(px(700.0), px(500.0)));
    main.run_until_parked();

    // The tabs of each window, the main one first; the active tab of the pane in use in
    // brackets.
    let state = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        workspace.read_with(cx, |workspace, cx| {
            let mut areas: Vec<_> = workspace.areas().collect();
            areas.sort_by_key(|area| area.detached);
            let of_area = |area: &&EditorArea| {
                let panes = area.group.panes().into_iter().map(|id| {
                    let pane = area.panes.iter().find(|pane| pane.entity_id() == id);
                    let pane = pane.unwrap();
                    let used = *pane == workspace.area.pane;
                    let pane = pane.read(cx);
                    let tab = |index: usize| {
                        let title = pane.title(index).unwrap().replace(".txt", "");
                        match used && pane.active_index() == Some(index) {
                            true => format!("[{title}]"),
                            false => title,
                        }
                    };
                    (0..pane.tab_count()).map(tab).collect::<Vec<_>>().join(" ")
                });
                panes.collect::<Vec<_>>().join(" | ")
            };
            areas.iter().map(of_area).collect::<Vec<_>>().join(" / ")
        })
    };
    assert_eq!(state(&mut main), "a b / [c]");
    let none = Modifiers::default();
    let bounds = |cx: &mut gpui::VisualTestContext| cx.update(|window, _| window.bounds());
    // Drags the tab `name` of the window of `cx` to `place` on the screen.
    let drag = |name: &str, place: gpui::Point<Pixels>, cx: &mut gpui::VisualTestContext| {
        let selector: &'static str = format!("tab-{name}.txt").leak();
        let start = cx.debug_bounds(selector).unwrap().center();
        let to = place - bounds(cx).origin;
        cx.simulate_mouse_down(start, MouseButton::Left, none);
        cx.simulate_mouse_move(start + point(px(10.0), px(0.0)), MouseButton::Left, none);
        cx.simulate_mouse_move(to, MouseButton::Left, none);
        cx.run_until_parked();
    };
    let let_go = |place: gpui::Point<Pixels>, cx: &mut gpui::VisualTestContext| {
        let to = place - bounds(cx).origin;
        cx.simulate_mouse_up(to, MouseButton::Left, none);
        cx.run_until_parked();
    };
    let (in_main, in_other) = (bounds(&mut main), bounds(&mut other));
    let only_other = in_other.origin + point(in_other.size.width - px(40.0), px(200.0));
    assert!(!in_main.contains(&only_other));
    // Under the main window, in the middle of the other's pane.
    let middle = in_other.origin + point(px(344.0), px(474.0));
    assert!(!in_main.contains(&middle));

    // To the middle of the detached window's pane, which shows where it lands meanwhile.
    drag("b", middle, &mut main);
    let shown = workspace.read_with(&main, |workspace, _| {
        let area = workspace.areas().find(|area| area.detached).unwrap();
        area.drop.map(|drop| drop.side)
    });
    assert_eq!(shown, Some(None));
    let_go(middle, &mut main);
    assert_eq!(state(&mut main), "a / c [b]");
    assert!(other.debug_bounds("tab-b.txt").is_some());
    // A second tab of the file goes back to the main window, on its tabs: one document in
    // both windows, so what is typed here is read there.
    other.dispatch_action(SplitRight);
    assert_eq!(state(&mut main), "a / c b | [b]");
    let area = workspace.read_with(&main, |workspace, _| workspace.main_area().bounds);
    let tabs_of_main = in_main.origin + area.origin + point(area.size.width - px(60.0), px(8.0));
    drag("b", tabs_of_main, &mut other);
    let_go(tabs_of_main, &mut other);
    assert_eq!(state(&mut main), "a [b] / c b");
    main.simulate_input("typed ");
    let text = workspace.read_with(&main, |workspace, cx| {
        let area = workspace.areas().find(|area| area.detached).unwrap();
        let view = area.pane.read(cx).view(1).unwrap();
        let editor = view.clone().downcast::<Editor>().unwrap();
        editor.read(cx).document().read(cx).buffer().text()
    });
    assert!(text.starts_with("typed "), "{text}");

    // To the right edge of that pane: a split there.
    drag("a", only_other, &mut main);
    let_go(only_other, &mut main);
    assert_eq!(state(&mut main), "b / c b | [a]");

    // Out of every window: a window of its own, where it was let go.
    let nowhere = in_other.bottom_right() + point(px(300.0), px(200.0));
    drag("c", nowhere, &mut other);
    let_go(nowhere, &mut other);
    assert_eq!(main.update(|_, cx| cx.windows().len()), 3);
    // The window in use is the first of the detached ones here.
    assert_eq!(state(&mut main), "b / [c] / b | a");
    let third_window = main.update(|_, cx| *cx.windows().last().unwrap());
    let mut third = gpui::VisualTestContext::from_window(third_window, &main);
    assert!(bounds(&mut third).contains(&nowhere));
    // Alone in its window, it stays there.
    drag("c", nowhere + point(px(2000.0), px(0.0)), &mut third);
    let_go(nowhere + point(px(2000.0), px(0.0)), &mut third);
    assert_eq!(main.update(|_, cx| cx.windows().len()), 3);

    // Back to the main window, on its tabs: the window it leaves closes with its last tab.
    drag("c", tabs_of_main, &mut third);
    let_go(tabs_of_main, &mut third);
    assert_eq!(main.update(|_, cx| cx.windows().len()), 2);
    assert_eq!(state(&mut main), "b [c] / b | a");
}

#[gpui::test]
fn the_bottom_dock_goes_out_to_a_window_of_its_own_and_back(cx: &mut TestAppContext) {
    let (workspace, main) = open_workspace(cx);
    let main_window = main.update(|window, _| window.window_handle());
    let focused_terminal = std::rc::Rc::new(std::cell::Cell::new(0));
    let focused = focused_terminal.clone();
    main.update(|_, cx| {
        let registry = cx.default_global::<BottomPanelRegistry>();
        for (id, title) in [("output", "Output"), ("terminal", "Terminal")] {
            let build = PlaceholderPanel::build(title);
            registry
                .register(id, title, xm_icons::Icon::Info, build)
                .unwrap();
        }
        assert!(registry.set_focus("terminal", move |_, _, _| focused.set(focused.get() + 1)));
        cx.refresh_windows();
    });
    main.run_until_parked();
    let click = |selector: &'static str, cx: &mut gpui::VisualTestContext| {
        let at = cx.debug_bounds(selector).expect(selector).center();
        cx.simulate_click(at, Modifiers::default());
        cx.run_until_parked();
    };
    let views = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, _| {
            let views = workspace.bottom_panel_views.iter();
            let mut views: Vec<_> = views
                .map(|(id, (_, view))| (id.to_string(), view.entity_id()))
                .collect();
            views.sort();
            views
        })
    };
    let active = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, _| {
            workspace.active_bottom_panel().map(ToString::to_string)
        })
    };
    let windows = |cx: &mut gpui::VisualTestContext| cx.update(|_, cx| cx.windows().len());
    let before = views(main);
    // Where the editor area ends in the main window: above the dock, or with none.
    let area = |cx: &mut gpui::VisualTestContext| {
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
        workspace.read_with(cx, |workspace, _| workspace.main_area().bounds.bottom())
    };
    let with_dock = area(main);

    // Out: a window with the dock and its tabs, and the main one without it.
    click("dock-pop-out", main);
    assert_eq!(windows(main), 2);
    let mut main = gpui::VisualTestContext::from_window(main_window, main);
    let dock_window = main.update(|_, cx| *cx.windows().last().unwrap());
    let mut dock = gpui::VisualTestContext::from_window(dock_window, &main);
    assert!(workspace.read_with(&main, |workspace, _| workspace.is_bottom_dock_out()));
    let without_dock = area(&mut main);
    assert!(without_dock > with_dock + px(100.0));
    assert!(dock.debug_bounds("dock-window-title").is_some());
    assert_eq!(dock.window_title().as_deref(), Some("Output"));
    // Its tabs choose the panel there, and the views are those it had.
    click("dock-tab-terminal", &mut dock);
    assert_eq!(active(&mut dock).as_deref(), Some("terminal"));
    assert_eq!(dock.window_title().as_deref(), Some("Terminal"));
    assert_eq!(views(&mut dock)[0], before[0]);

    // Its key in the main window, and a panel's command, go to its window: it is not
    // hidden, and the panel gets the keyboard there.
    main.simulate_keystrokes("cmd-j");
    main.run_until_parked();
    let visible = workspace.read_with(&main, |workspace, _| workspace.bottom_dock.is_visible());
    assert!(visible && windows(&mut main) == 2);
    main.dispatch_action(ShowBottomPanel {
        id: "terminal".into(),
    });
    main.run_until_parked();
    assert_eq!(focused_terminal.get(), 1);
    assert_eq!(area(&mut main), without_dock);

    // Back with its button: where it was, as tall as it was, the panel it showed.
    click("dock-back", &mut dock);
    assert_eq!(windows(&mut main), 1);
    assert_eq!(area(&mut main), with_dock);
    assert_eq!(active(&mut main).as_deref(), Some("terminal"));

    // Out again, and back by closing its window.
    click("dock-pop-out", &mut main);
    let dock_window = main.update(|_, cx| *cx.windows().last().unwrap());
    let mut dock = gpui::VisualTestContext::from_window(dock_window, &main);
    assert!(dock.simulate_close());
    // The test platform leaves the closing to us.
    dock.update(|window, _| window.remove_window());
    dock.run_until_parked();
    assert!(!workspace.read_with(&main, |workspace, _| workspace.is_bottom_dock_out()));
    assert_eq!(area(&mut main), with_dock);

    // Out once more: it closes with the main window.
    click("dock-pop-out", &mut main);
    assert_eq!(windows(&mut main), 2);
    let closes = main.update(|window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.window_should_close(window, cx)
        })
    });
    assert!(closes);
    main.run_until_parked();
    assert_eq!(main.update(|_, cx| cx.windows().len()), 1);
}

#[gpui::test]
fn the_side_docks_go_out_to_windows_of_their_own_and_back(cx: &mut TestAppContext) {
    let folder = TestFolder::new("side-dock-out", &["a.txt"]);
    let (workspace, main) = open_workspace(cx);
    let main_window = main.update(|window, _| window.window_handle());
    workspace.update_in(main, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap()
    });
    main.update(|_, cx| {
        let registry = cx.default_global::<SecondarySidePanelRegistry>();
        let build = PlaceholderPanel::build("Chat");
        registry
            .register("chat", "Chat", xm_icons::Icon::Info, build)
            .unwrap();
        cx.refresh_windows();
    });
    let explorer = explorer_of(&workspace, main);
    let mut main = gpui::VisualTestContext::from_window(main_window, main);
    let click = |selector: &'static str, cx: &mut gpui::VisualTestContext| {
        let at = cx.debug_bounds(selector).expect(selector).center();
        cx.simulate_click(at, Modifiers::default());
        cx.run_until_parked();
    };
    // Where the editor area is in the main window: between the docks, or to the edges.
    let area = |cx: &mut gpui::VisualTestContext| {
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
        let bounds = workspace.read_with(cx, |workspace, _| workspace.main_area().bounds);
        (bounds.left(), bounds.right())
    };
    let windows = |cx: &mut gpui::VisualTestContext| cx.update(|_, cx| cx.windows().len());
    let last_window = |cx: &mut gpui::VisualTestContext| {
        let window = cx.update(|_, cx| *cx.windows().last().unwrap());
        gpui::VisualTestContext::from_window(window, cx)
    };
    let shown = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, _| {
            let side = workspace.side_dock.is_visible();
            (side, workspace.secondary_dock.is_visible())
        })
    };
    let (left, right) = area(&mut main);

    // The side dock out: the editor area takes its place, and its window is the Explorer.
    click("side-dock-pop-out", &mut main);
    assert_eq!(windows(&mut main), 2);
    let mut side = last_window(&mut main);
    let (without, _) = area(&mut main);
    assert!(without < left - px(100.0), "{without:?} {left:?}");
    assert_eq!(side.window_title().as_deref(), Some("Explorer"));
    // What the Explorer does is done there.
    side.dispatch_action(NewFile);
    side.simulate_input("made.txt");
    side.simulate_keystrokes("enter");
    assert_eq!(explorer_rows(&explorer, &mut side), ["a.txt", "made.txt"]);
    assert!(folder.0.join("made.txt").is_file());
    // The new file opened in the editor, which has the keyboard: back to the tree.
    side.run_until_parked();
    explorer.update_in(&mut side, |explorer, window, _| explorer.focus_tree(window));
    side.dispatch_action(RenameEntry);
    side.run_until_parked();
    side.simulate_keystrokes("cmd-a backspace");
    side.simulate_input("named.txt");
    side.simulate_keystrokes("enter");
    assert_eq!(explorer_rows(&explorer, &mut side), ["a.txt", "named.txt"]);
    // Its key and the rail in the main window do not hide it: they go to its window.
    main.simulate_keystrokes("cmd-b");
    workspace.update(&mut main, |workspace, cx| {
        workspace.select_panel(&"explorer".into(), cx)
    });
    main.run_until_parked();
    assert!(shown(&mut main).0 && windows(&mut main) == 2);
    assert_eq!(area(&mut main).0, without);
    // Back with its button, where and as wide as it was.
    click("side-dock-back", &mut side);
    assert_eq!(windows(&mut main), 1);
    assert_eq!(area(&mut main), (left, right));

    // The secondary side dock the same, and back by closing its window.
    click("secondary-dock-pop-out", &mut main);
    assert_eq!(windows(&mut main), 2);
    let mut secondary = last_window(&mut main);
    assert_eq!(secondary.window_title().as_deref(), Some("Chat"));
    let (_, without) = area(&mut main);
    assert!(without > right + px(100.0), "{without:?} {right:?}");
    main.simulate_keystrokes("cmd-alt-b");
    main.run_until_parked();
    assert!(shown(&mut main).1 && area(&mut main).1 == without);
    assert!(secondary.simulate_close());
    // The test platform leaves the closing to us.
    secondary.update(|window, _| window.remove_window());
    assert_eq!(area(&mut main), (left, right));
}

#[gpui::test]
fn a_dock_window_has_the_palette_and_closing_it_puts_the_dock_back(cx: &mut TestAppContext) {
    let folder = TestFolder::new("dock-palette", &["a.txt"]);
    let (workspace, main) = open_workspace(cx);
    let main_window = main.update(|window, _| window.window_handle());
    workspace.update_in(main, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap();
        workspace.pop_out_side_dock(window, cx);
    });
    main.run_until_parked();
    let mut main = gpui::VisualTestContext::from_window(main_window, main);
    let side_window = main.update(|_, cx| *cx.windows().last().unwrap());
    let mut side = gpui::VisualTestContext::from_window(side_window, &main);
    // The titles the palette lists, if it is open.
    let listed = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        workspace.read_with(cx, |workspace, cx| {
            let (palette, _) = workspace.command_palette.as_ref()?;
            let rows = palette.read(cx).rows().map(ToString::to_string);
            Some(rows.collect::<Vec<_>>())
        })
    };
    let has = |rows: &[String], title: &str| rows.iter().any(|row| row == title);

    // Its key opens it in the dock's window, and not in the main one.
    side.simulate_keystrokes("cmd-shift-p");
    let there = listed(&mut side).expect("open");
    let drawn = |cx: &mut gpui::VisualTestContext| {
        cx.update(|window, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.render_palette_overlay(window, cx).is_some()
            })
        })
    };
    assert!(drawn(&mut side) && !drawn(&mut main));
    // What the dock and the application do is listed; what the main window alone does
    // is not.
    for title in ["New File in Folder...", "Find in Files", "Close Window"] {
        assert!(has(&there, title), "{title} is missing: {there:?}");
    }
    for title in ["Toggle Panel", "Split Right", "Save", "Go to File..."] {
        assert!(!has(&there, title), "{title} in a dock window");
    }
    // Escape closes it, and the keyboard is still in that window: what is chosen next is
    // done there.
    side.simulate_keystrokes("escape");
    assert!(listed(&mut side).is_none());
    side.simulate_keystrokes("cmd-shift-p");
    side.simulate_input("New File in Folder");
    side.simulate_keystrokes("enter");
    side.simulate_input("made.txt");
    side.simulate_keystrokes("enter");
    side.run_until_parked();
    assert!(folder.0.join("made.txt").is_file());
    // The main window's palette is its own, as before.
    main.simulate_keystrokes("cmd-shift-p");
    let here = listed(&mut main).expect("open");
    assert!(drawn(&mut main) && !drawn(&mut side));
    assert!(has(&here, "Toggle Panel") && has(&here, "Save"));
    main.simulate_keystrokes("escape");

    // Close Window in the dock's window puts the dock back.
    side.dispatch_action(CloseWindow);
    side.run_until_parked();
    assert_eq!(main.update(|_, cx| cx.windows().len()), 1);
    let out = workspace.read_with(&main, |workspace, _| {
        workspace.is_dock_out(crate::activity_bar::PanelDock::Side)
    });
    assert!(!out);
}

#[gpui::test]
fn a_folder_opens_with_the_splits_of_its_editor_area(cx: &mut TestAppContext) {
    let sessions = TestFolder::new("splits-sessions", &[]);
    let folder = TestFolder::new("splits", &["a.txt", "b.txt", "c.txt", "d.txt"]);
    let root = folder.0.canonicalize().unwrap();
    cx.update(|cx| cx.set_global(SessionStore(sessions.0.clone())));
    let (workspace, cx) = open_new_window(cx);
    let open_folder = |cx: &mut gpui::VisualTestContext| {
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_folder(&root, window, cx).unwrap()
        });
        cx.run_until_parked();
    };
    let open = |name: &str, cx: &mut gpui::VisualTestContext| {
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_file(root.join(name), window, cx)
        });
    };
    // (the share of the first part of each split, the active tab of each pane)
    let shape = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, cx| {
            let dividers = workspace.area.group.dividers();
            let ratios: Vec<_> = dividers.iter().map(|it| (it.axis, it.ratio)).collect();
            let order = workspace.area.group.panes();
            let shown = order.iter().map(|id| {
                let pane = workspace
                    .panes()
                    .iter()
                    .find(|pane| pane.entity_id() == *id);
                pane.unwrap()
                    .read(cx)
                    .active_title()
                    .map(ToString::to_string)
            });
            (ratios, shown.collect::<Vec<_>>())
        })
    };
    // Goes to the tab `title` of the pane that is `pane` in the layout.
    let go = |pane: usize, title: &str, cx: &mut gpui::VisualTestContext| {
        workspace.update_in(cx, |workspace, window, cx| {
            let id = workspace.area.group.panes()[pane];
            let panes = workspace.panes().iter();
            let pane = panes
                .clone()
                .find(|pane| pane.entity_id() == id)
                .unwrap()
                .clone();
            pane.update(cx, |pane, cx| {
                let index = (0..pane.tab_count())
                    .find(|index| pane.title(*index).is_some_and(|it| it.as_ref() == title));
                pane.activate_tab(index.unwrap());
                cx.notify();
            });
            workspace.activate_pane(&pane, cx);
            workspace.focus_active_tab(window, cx);
        });
        cx.run_until_parked();
    };
    open_folder(cx);
    // a and b at the left; at the right b again over c and d, the user on c.
    open("a.txt", cx);
    open("b.txt", cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.split_active_tab(Direction::Right, window, cx);
        workspace.split_pane(Direction::Down, window, cx);
        workspace.area.group.set_ratio(0, 0.3);
        workspace.area.group.set_ratio(1, 0.6);
    });
    open("d.txt", cx);
    open("c.txt", cx);
    open("a.txt", cx);
    cx.simulate_input("typed ");
    cx.simulate_keystrokes("cmd-s");
    go(2, "c.txt", cx);
    let before = panes_state(&workspace, cx);
    assert_eq!(before, "a.txt,b.txt | b.txt | [d.txt,c.txt]");
    let shape_before = shape(cx);
    assert_eq!(shape_before.1[0].as_deref(), Some("a.txt"));

    // Closed and opened again: the same panes, as big, each with its tabs and the one it
    // showed, and the user where they were.
    let close = |cx: &mut gpui::VisualTestContext| {
        cx.dispatch_action(CloseFolder);
        cx.run_until_parked();
        if cx.has_pending_prompt() {
            cx.simulate_prompt_answer("Save");
            cx.run_until_parked();
        }
        assert_eq!(panes_state(&workspace, cx), "[]");
    };
    close(cx);
    open_folder(cx);
    assert_eq!(panes_state(&workspace, cx), before);
    assert_eq!(shape(cx), shape_before);
    // The file of two panes is one document.
    go(1, "b.txt", cx);
    cx.simulate_input("both ");
    let texts = workspace.read_with(cx, |workspace, cx| {
        let editors = workspace.panes().iter().filter_map(|pane| {
            let pane = pane.read(cx);
            let index = (0..pane.tab_count()).find(|index| {
                pane.title(*index)
                    .is_some_and(|title| title.as_ref() == "b.txt")
            })?;
            pane.view(index)?.clone().downcast::<Editor>().ok()
        });
        let text = |editor: Entity<Editor>| editor.read(cx).document().read(cx).buffer().text();
        editors.map(text).collect::<Vec<_>>()
    });
    assert_eq!(texts.len(), 2);
    assert!(
        texts.iter().all(|text| text.starts_with("both ")),
        "{texts:?}"
    );
    cx.simulate_keystrokes("cmd-s");

    // The files of a pane gone: the pane is not made, and the rest is as it was.
    close(cx);
    std::fs::remove_file(root.join("c.txt")).unwrap();
    std::fs::remove_file(root.join("d.txt")).unwrap();
    open_folder(cx);
    let state = panes_state(&workspace, cx).replace(['[', ']'], "");
    assert_eq!(state, "a.txt,b.txt | b.txt");
}

#[cfg(unix)]
#[gpui::test]
fn what_runs_is_run_and_stopped_from_a_dock_window(cx: &mut TestAppContext) {
    let folder = TestFolder::new("run-in-dock", &["cards.toml"]);
    let home = folder.0.canonicalize().unwrap();
    let (workspace, main) = open_workspace(cx);
    let main_window = main.update(|window, _| window.window_handle());
    workspace.update_in(main, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap();
        workspace.pop_out_bottom_dock(window, cx);
    });
    main.update(|_, cx| {
        let serve = RunConfiguration {
            id: "serve".into(),
            label: "SERVE".into(),
            program: "sh".into(),
            args: vec!["-c".into(), "sleep 600".into()],
            cwd: None,
            env: Vec::new(),
            debug: None,
        };
        let all = cx.default_global::<RunConfigurations>();
        all.add_root("acme", &home);
        assert!(all.set("acme", &home, vec![serve]));
    });
    main.run_until_parked();
    let mut main = gpui::VisualTestContext::from_window(main_window, main);
    let dock_window = main.update(|_, cx| *cx.windows().last().unwrap());
    let mut dock = gpui::VisualTestContext::from_window(dock_window, &main);
    let runs = |cx: &mut gpui::VisualTestContext| -> Vec<String> {
        cx.run_until_parked();
        workspace.read_with(cx, |workspace, _| {
            let short = |run: &RunState| format!("{} {:?}", run.id, run.status);
            workspace.runs().map(short).collect()
        })
    };
    let wait = |expected: &[&str], cx: &mut gpui::VisualTestContext| {
        let start = std::time::Instant::now();
        while runs(cx) != expected {
            let late = start.elapsed() > std::time::Duration::from_secs(20);
            assert!(!late, "{:?}", runs(cx));
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    };
    // The titles the dock window's palette lists, opened with its key and closed again.
    let listed = |cx: &mut gpui::VisualTestContext| {
        cx.simulate_keystrokes("cmd-shift-p");
        cx.run_until_parked();
        let rows = workspace.read_with(cx, |workspace, cx| {
            let (palette, _) = workspace.command_palette.as_ref().unwrap();
            let rows = palette.read(cx).rows().map(ToString::to_string);
            rows.collect::<Vec<_>>()
        });
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        rows
    };
    let (again, stop) = ("Run: Run Last".to_string(), "Run: Stop".to_string());

    // Nothing runs nor ran: neither can be used, and their keys do nothing.
    let rows = listed(&mut dock);
    assert!(!rows.contains(&again) && !rows.contains(&stop), "{rows:?}");
    dock.simulate_keystrokes("ctrl-f5 ctrl-shift-f5");
    assert!(runs(&mut dock).is_empty());

    // With something running, both are listed there, and their keys work there.
    let started = workspace.update(&mut dock, |workspace, cx| {
        workspace.start_run("acme", &home, "serve", cx)
    });
    assert!(started);
    let rows = listed(&mut dock);
    assert!(rows.contains(&again) && rows.contains(&stop), "{rows:?}");
    dock.simulate_keystrokes("ctrl-shift-f5");
    wait(&["serve Stopped"], &mut dock);
    dock.simulate_keystrokes("ctrl-f5");
    assert_eq!(runs(&mut dock), ["serve Running"]);
    dock.dispatch_action(StopRun);
    wait(&["serve Stopped"], &mut dock);
}

#[gpui::test]
fn where_the_window_is_left_is_remembered_for_the_next_run(cx: &mut TestAppContext) {
    let sessions = TestFolder::new("window-place", &[]);
    // Without a place to remember in, nothing is known.
    assert!(cx.update(|cx| crate::saved_window_place(cx)).is_none());
    cx.update(|cx| cx.set_global(SessionStore(sessions.0.clone())));
    assert!(cx.update(|cx| crate::saved_window_place(cx)).is_none());
    let (_workspace, cx) = open_new_window(cx);
    let saved = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        cx.update(|_, cx| crate::saved_window_place(cx))
    };
    let screen = cx.update(|window, cx| window.display(cx).unwrap());

    // Resized: written once it is left so, not before.
    cx.simulate_resize(gpui::size(px(900.0), px(700.0)));
    assert!(saved(cx).is_none());
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(200));
    cx.simulate_resize(gpui::size(px(1000.0), px(640.0)));
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(300));
    assert!(saved(cx).is_none());
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(200));
    let (bounds, display) = saved(cx).expect("written");
    let at = cx.update(|window, _| window.bounds());
    assert_eq!(at.size, gpui::size(px(1000.0), px(640.0)));
    assert!(bounds == gpui::WindowBounds::Windowed(at));
    assert_eq!(display, Some(screen.id()));

    // Bigger than the screen is now, or on a screen that is not there: wholly on one that is.
    let file = sessions.0.join("window.toml");
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains(&screen.uuid().unwrap().to_string()), "{text}");
    let write = |screen: &str, x: f32, width: f32| {
        let place = xm_project::WindowPlace {
            screen: Some(screen.to_owned()),
            x,
            y: 2000.0,
            width,
            height: 600.0,
            full_screen: false,
        };
        place.save(&sessions.0).unwrap();
    };
    let all = screen.bounds();
    write(&screen.uuid().unwrap().to_string(), 1800.0, 800.0);
    let (bounds, _) = saved(cx).unwrap();
    let gpui::WindowBounds::Windowed(bounds) = bounds else {
        panic!("not full screen");
    };
    assert_eq!(bounds.bottom_right(), all.bottom_right());
    assert_eq!(bounds.size, gpui::size(px(800.0), px(600.0)));
    write("a screen that was unplugged", 5000.0, 800.0);
    let (bounds, display) = saved(cx).unwrap();
    let gpui::WindowBounds::Windowed(bounds) = bounds else {
        panic!("not full screen");
    };
    assert_eq!(bounds.center(), all.center());
    assert_eq!(display, Some(screen.id()));
}

#[gpui::test]
fn a_folder_opens_with_the_other_windows_it_had(cx: &mut TestAppContext) {
    let sessions = TestFolder::new("windows-sessions", &[]);
    let folder = TestFolder::new("windows", &["a.txt", "b.txt", "c.txt", "d.txt"]);
    let root = folder.0.canonicalize().unwrap();
    cx.update(|cx| cx.set_global(SessionStore(sessions.0.clone())));
    let (workspace, main) = open_new_window(cx);
    let main_window = main.update(|window, _| window.window_handle());
    main.update(|_, cx| {
        let registry = cx.default_global::<BottomPanelRegistry>();
        let build = PlaceholderPanel::build("Output");
        registry
            .register("output", "Output", xm_icons::Icon::Info, build)
            .unwrap();
    });
    let mut main = gpui::VisualTestContext::from_window(main_window, main);
    let open_folder = |cx: &mut gpui::VisualTestContext| {
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_folder(&root, window, cx).unwrap()
        });
        cx.run_until_parked();
    };
    // The tabs of each window, the main one first, pane by pane; then the docks that are
    // out, and the window the user is in.
    let state = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        workspace.read_with(cx, |workspace, cx| {
            let mut areas: Vec<_> = workspace.areas().collect();
            areas.sort_by_key(|area| area.detached);
            let of_area = |area: &&EditorArea| {
                let panes = area.group.panes().into_iter().map(|id| {
                    let pane = area.panes.iter().find(|pane| pane.entity_id() == id);
                    let pane = pane.unwrap().read(cx);
                    let title = |index| pane.title(index).unwrap().replace(".txt", "");
                    (0..pane.tab_count())
                        .map(title)
                        .collect::<Vec<_>>()
                        .join(" ")
                });
                panes.collect::<Vec<_>>().join(" | ")
            };
            let tabs = areas.iter().map(of_area).collect::<Vec<_>>().join(" / ");
            let docks = workspace.dock_windows.len();
            (tabs, docks, !workspace.area.detached)
        })
    };
    let windows = |cx: &mut gpui::VisualTestContext| cx.update(|_, cx| cx.windows().len());
    open_folder(&mut main);
    for name in ["a.txt", "b.txt", "c.txt"] {
        workspace.update_in(&mut main, |workspace, window, cx| {
            workspace.open_file(root.join(name), window, cx)
        });
    }
    // c in a window of its own, split in two there with d; the bottom dock in another.
    main.dispatch_action(MoveTabToNewWindow);
    main.run_until_parked();
    let other_window = main.update(|_, cx| *cx.windows().last().unwrap());
    let mut other = gpui::VisualTestContext::from_window(other_window, &main);
    other.dispatch_action(SplitRight);
    workspace.update_in(&mut other, |workspace, window, cx| {
        workspace.open_file(root.join("d.txt"), window, cx)
    });
    other.simulate_resize(gpui::size(px(700.0), px(500.0)));
    workspace.update_in(&mut main, |workspace, window, cx| {
        workspace.pop_out_bottom_dock(window, cx)
    });
    let before = state(&mut main);
    assert_eq!((before.0.as_str(), before.1), ("a b / c | c d", 1));
    assert_eq!(windows(&mut main), 3);

    // The folder closed: its windows go, and the dock is put back by hand.
    let close = |cx: &mut gpui::VisualTestContext| {
        // The user is in the main window, in its pane.
        workspace.update_in(cx, |workspace, window, cx| {
            let pane = workspace.main_area().pane.clone();
            workspace.activate_pane(&pane, cx);
            workspace.focus_active_tab(window, cx);
        });
        cx.dispatch_action(CloseFolder);
        cx.run_until_parked();
    };
    close(&mut main);
    workspace.update_in(&mut main, |workspace, window, cx| {
        workspace.put_dock_back(crate::activity_bar::PanelDock::Bottom, window, cx)
    });
    assert_eq!(
        (state(&mut main), windows(&mut main)),
        (("".into(), 0, true), 1)
    );

    // Opened again: the three windows, each with what it had, and the user in the main one.
    open_folder(&mut main);
    assert_eq!(state(&mut main), ("a b / c | c d".into(), 1, true));
    assert_eq!(windows(&mut main), 3);
    // The detached window is as big as it was left, and c is one document in its two panes.
    let sizes = main.update(|_, cx| {
        let mut sizes = Vec::new();
        for window in cx.windows() {
            // The main one is the one at hand: it is not asked.
            let size = window.update(cx, |_, window, _| window.bounds().size);
            sizes.extend(size.ok());
        }
        sizes
    });
    assert!(
        sizes.contains(&gpui::size(px(700.0), px(500.0))),
        "{sizes:?}"
    );
    let documents = workspace.read_with(&main, |workspace, cx| {
        let area = workspace.areas().find(|area| area.detached).unwrap();
        let first = |pane: &Entity<Pane>| pane.read(cx).view(0).unwrap().clone();
        let document = |view: gpui::AnyView| {
            let editor = view.downcast::<Editor>().unwrap();
            editor.read(cx).document().entity_id()
        };
        area.panes
            .iter()
            .map(first)
            .map(document)
            .collect::<Vec<_>>()
    });
    assert_eq!(documents[0], documents[1]);

    // A window whose files are all gone is not opened; the dock's is.
    close(&mut main);
    workspace.update_in(&mut main, |workspace, window, cx| {
        workspace.put_dock_back(crate::activity_bar::PanelDock::Bottom, window, cx)
    });
    std::fs::remove_file(root.join("c.txt")).unwrap();
    std::fs::remove_file(root.join("d.txt")).unwrap();
    open_folder(&mut main);
    assert_eq!(state(&mut main), ("a b".into(), 1, true));
    assert_eq!(windows(&mut main), 2);
}

#[gpui::test]
fn the_window_a_tab_leaves_still_takes_commands(cx: &mut TestAppContext) {
    let folder = TestFolder::new("window-left", &["a.txt", "b.txt", "c.txt"]);
    let root = folder.0.canonicalize().unwrap();
    let (workspace, main) = open_new_window(cx);
    let main_window = main.update(|window, _| window.window_handle());
    let mut main = gpui::VisualTestContext::from_window(main_window, main);
    for name in ["a.txt", "b.txt", "c.txt"] {
        workspace.update_in(&mut main, |workspace, window, cx| {
            workspace.open_file(root.join(name), window, cx)
        });
    }
    let tabs = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        workspace.read_with(cx, |workspace, cx| {
            let pane = workspace.main_area().pane.read(cx);
            let title = |index| pane.title(index).unwrap().to_string();
            (0..pane.tab_count()).map(title).collect::<Vec<_>>()
        })
    };
    // The user comes back to the main window without a click in it, as with cmd-`, and
    // closes the tab it shows.
    let back = |cx: &mut gpui::VisualTestContext| {
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.window_activated(window, cx)
        });
        cx.dispatch_action(CloseActiveTab);
    };
    // c to a window of its own: the main one, not clicked, closes the tab it shows now.
    main.dispatch_action(MoveTabToNewWindow);
    assert_eq!(tabs(&mut main), ["a.txt", "b.txt"]);
    back(&mut main);
    assert_eq!(tabs(&mut main), ["a.txt"]);

    // The same after a tab is dropped in the other window, as when it is dragged there.
    workspace.update_in(&mut main, |workspace, window, cx| {
        workspace.open_file(root.join("b.txt"), window, cx)
    });
    assert_eq!(tabs(&mut main), ["a.txt", "b.txt"]);
    let other_window = main.update(|_, cx| *cx.windows().last().unwrap());
    let mut other = gpui::VisualTestContext::from_window(other_window, &main);
    workspace.update_in(&mut other, |workspace, window, cx| {
        let source = workspace.main_area().pane.clone();
        let area = workspace.areas().find(|area| area.detached).unwrap();
        let target = area.pane.clone();
        let view = source.read(cx).view(1).unwrap().entity_id();
        let tab = DraggedTab::new(source.entity_id(), view, "b.txt".into());
        workspace.drop_tab(&tab, &target, None, None, window, cx);
    });
    assert_eq!(tabs(&mut main), ["a.txt"]);
    back(&mut main);
    assert_eq!(tabs(&mut main), [] as [&str; 0]);
}

#[gpui::test]
fn a_setting_shows_the_rail_with_icons_only(cx: &mut TestAppContext) {
    let folder = TestFolder::new("rail-labels", &["settings.toml"]);
    let settings = folder.0.join("settings.toml");
    cx.update(|cx| {
        let mut registry = xm_settings::SettingsRegistry::default();
        crate::register_rail_settings(&mut registry).unwrap();
        init_settings(registry, Some(settings.clone()), cx);
    });
    let (workspace, cx) = open_workspace(cx);
    cx.update(|_, cx| {
        let panels = cx.default_global::<SidePanelRegistry>();
        let build = |_, _: &mut Window, cx: &mut App| cx.new(|_| gpui::Empty).into();
        for (id, title) in [("acme.one", "One"), ("acme.two", "Two")] {
            let icon = PanelIcon::Owner {
                id: "acme".into(),
                name: "Acme Tools".into(),
            };
            panels.register(id, title, icon, build).unwrap();
        }
        cx.global_mut::<SidePanelRegistry>()
            .set_badge("search", Some(1234));
    });
    let set = |text: &str, cx: &mut gpui::VisualTestContext| {
        std::fs::write(&settings, text).unwrap();
        cx.executor().advance_clock(xm_settings::READ_INTERVAL);
        cx.run_until_parked();
    };
    let bounds = |what: &'static str, cx: &mut gpui::VisualTestContext| cx.debug_bounds(what);
    // Room for the IDE's four and More, with their names.
    cx.simulate_resize(gpui::size(px(1200.0), px(480.0)));
    cx.run_until_parked();
    let wide = sizes().rail_width;
    let entry = bounds("rail-entry-search", cx).unwrap();
    assert_eq!((entry.size.width, entry.size.height), (wide, px(64.0)));
    assert!(bounds("rail-label-search", cx).is_some());
    assert!(bounds("rail-entry-more", cx).is_some());
    let switcher = bounds("project-switcher", cx).unwrap().left();

    // Without them, at once: narrower, lower, and what is after the rail moves with it.
    set("rail.labels = false\n", cx);
    let entry = bounds("rail-entry-search", cx).unwrap();
    assert_eq!((entry.size.width, entry.size.height), (px(52.0), px(44.0)));
    let icon = bounds("rail-icon-search", cx).unwrap();
    assert_eq!(icon.center().x, px(26.0));
    assert!(bounds("rail-entry-acme.two", cx).is_some());
    let badge = bounds("rail-badge-search", cx).unwrap();
    assert!(badge.right() <= px(52.0), "{badge:?}");
    let moved = switcher - bounds("project-switcher", cx).unwrap().left();
    assert_eq!(moved, wide - px(52.0));
    // The name is said beside the pointer.
    says_what_it_does("rail-entry-search", "Search", cx);
    // A click still shows the panel.
    let at = bounds("rail-entry-search", cx).unwrap().center();
    cx.simulate_click(at, Modifiers::default());
    let active = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, _| workspace.active_panel.clone())
    };
    assert_eq!(active(cx).unwrap().as_ref(), "search");

    // The lower entries are what More counts with: all six fit where five did not, and in a
    // lower window its menu opens beside the narrower rail.
    assert!(bounds("rail-entry-more", cx).is_none());
    cx.simulate_resize(gpui::size(px(1200.0), px(330.0)));
    cx.run_until_parked();
    let more = bounds("rail-entry-more", cx).unwrap();
    cx.simulate_click(more.center(), Modifiers::default());
    cx.run_until_parked();
    // Where the wider rail would still be.
    let row = bounds("menu-row-0", cx).unwrap();
    assert!(row.left() > more.right() && row.left() < wide, "{row:?}");
    assert!(row.top() >= more.top(), "{row:?}");
    cx.simulate_keystrokes("escape");

    // With the names again.
    set("", cx);
    assert!(bounds("rail-label-search", cx).is_some());
    assert_eq!(bounds("rail-entry-search", cx).unwrap().size.width, wide);
}

#[gpui::test]
fn search_everywhere_lists_files_commands_and_symbols_in_groups(cx: &mut TestAppContext) {
    let roots = ["app", "lib"];
    let files = [
        "app/cards.toml",
        "app/a.card",
        "lib/cards.toml",
        "lib/a.card",
    ];
    let folder = TestFolder::new("search-everywhere", &files);
    let real = folder.0.canonicalize().unwrap();
    let (workspace, cx) = open_workspace(cx);
    let listed = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        workspace.read_with(cx, |workspace, cx| {
            let popup = workspace.search_everywhere.as_ref();
            popup.map(|(popup, _)| popup.read(cx).listed())
        })
    };
    let group = |name: &str, listed: &[String]| -> Vec<String> {
        let rows = listed.iter().skip_while(|row| *row != name).skip(1);
        rows.take_while(|row| !row.ends_with(':'))
            .cloned()
            .collect()
    };
    let active = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, cx| {
            let title = workspace.pane().read(cx).active_title();
            title.map(|title| title.to_string())
        })
    };

    // No folder, so no files, and no server to ask for symbols: the commands alone.
    cx.dispatch_action(SearchEverywhere);
    cx.simulate_input("go to fi");
    assert_eq!(listed(cx).unwrap()[..2], ["Commands:", "Go to File..."]);
    cx.simulate_keystrokes("escape");
    assert_eq!(listed(cx), None);

    cx.update(|_, cx| declare_card_server(&[], cx));
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&real, window, cx).unwrap();
        for root in roots {
            workspace.open_file(real.join(root).join("a.card"), window, cx);
        }
    });
    let start = std::time::Instant::now();
    let wait = |what: &str,
                cx: &mut gpui::VisualTestContext,
                done: &dyn Fn(&mut gpui::VisualTestContext) -> bool| loop {
        workspace.update(cx, |workspace, cx| {
            workspace.refresh_language_servers(cx);
            workspace.sync_documents(cx);
        });
        cx.executor().advance_clock(project::WATCH_INTERVAL);
        cx.run_until_parked();
        if done(cx) {
            return;
        }
        let waited = start.elapsed() < std::time::Duration::from_secs(30);
        assert!(waited, "timed out waiting for {what}");
        std::thread::sleep(std::time::Duration::from_millis(10));
    };
    wait("the servers and the files", cx, &|cx| {
        workspace.read_with(cx, |workspace, _| {
            let servers = workspace.language_servers();
            let ready = |it: &&RunningLanguageServer| it.state == LanguageServerState::Ready;
            let listed = workspace
                .file_index
                .as_ref()
                .map(|index| index.files().len());
            servers.iter().filter(ready).count() == roots.len() && listed == Some(files.len())
        })
    });

    // With nothing typed: the files, those opened last first, and the commands.
    cx.dispatch_action(SearchEverywhere);
    let shown = listed(cx).unwrap();
    let recent = ["lib/a.card", "app/a.card"];
    assert_eq!(group("Files:", &shown)[..2], recent);
    assert_eq!(group("Commands:", &shown).len(), 5);
    assert!(group("Symbols:", &shown).is_empty());

    // Typed: the three groups, in that order, the symbols as the servers answer.
    cx.simulate_input("a");
    wait("the symbols", cx, &|cx| {
        group("Symbols:", &listed(cx).unwrap()).len() == 4
    });
    let shown = listed(cx).unwrap();
    let names: Vec<&String> = shown.iter().filter(|row| row.ends_with(':')).collect();
    assert_eq!(names, ["Files:", "Commands:", "Symbols:"]);
    assert_eq!(group("Files:", &shown).len(), 4);
    assert!(!group("Commands:", &shown).is_empty());
    let mut symbols = group("Symbols:", &shown);
    symbols.sort();
    assert_eq!(symbols, ["one_app", "shared", "shared", "two_app"]);
    assert!(cx.debug_bounds("everywhere-group-Symbols").is_some());
    // The last row is a symbol: chosen, its file is shown.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_file(real.join("app/cards.toml"), window, cx)
    });
    let rows = shown.iter().filter(|row| !row.ends_with(':')).count();
    let last: &'static str = format!("everywhere-row-{}", rows - 1).leak();
    let at = cx.debug_bounds(last).unwrap().center();
    cx.simulate_click(at, Modifiers::default());
    assert_eq!(listed(cx), None);
    assert_eq!(active(cx).as_deref(), Some("a.card"));

    // A file, with the keyboard.
    cx.dispatch_action(SearchEverywhere);
    cx.simulate_input("libcardstoml");
    wait("the file", cx, &|cx| {
        group("Files:", &listed(cx).unwrap()) == ["lib/cards.toml"]
    });
    cx.simulate_keystrokes("enter");
    assert_eq!(listed(cx), None);
    assert_eq!(active(cx).as_deref(), Some("cards.toml"));

    // A command: Go to File, which is still there for files alone, as the palette is for
    // commands.
    cx.dispatch_action(SearchEverywhere);
    cx.simulate_input("go to fi");
    wait("no file", cx, &|cx| {
        listed(cx).unwrap()[..2] == ["Commands:", "Go to File..."]
    });
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    let open = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, _| {
            let finder = workspace.file_finder.is_some();
            let palette = workspace.command_palette.is_some();
            (finder, palette, workspace.search_everywhere.is_some())
        })
    };
    assert_eq!(open(cx), (true, false, false));
    cx.dispatch_action(ToggleCommandPalette);
    assert_eq!(open(cx), (false, true, false));
    cx.dispatch_action(SearchEverywhere);
    assert_eq!(open(cx), (false, false, true));
}

#[gpui::test]
fn go_back_and_go_forward_go_through_the_places_visited(cx: &mut TestAppContext) {
    let folder = TestFolder::new("places", &["a.txt", "b.txt", "c.txt"]);
    let root = folder.0.canonicalize().unwrap();
    let lines: String = (0..300).map(|line| format!("line {line}\n")).collect();
    std::fs::write(root.join("a.txt"), lines).unwrap();
    let (workspace, cx) = open_new_window(cx);
    let open = |name: &str, cx: &mut gpui::VisualTestContext| {
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_file(root.join(name), window, cx)
        });
        cx.run_until_parked();
    };
    // The cursor of the active editor goes to the start of `line`, counted from one.
    let move_to = |line: usize, cx: &mut gpui::VisualTestContext| {
        workspace.update(cx, |workspace, cx| {
            let editor = workspace.active_editor(cx).unwrap();
            editor.update(cx, |editor, cx| {
                let at = xm_text::Point::new(line - 1, 0);
                let offset = editor.buffer().point_to_offset(at).unwrap();
                editor.set_selections(xm_text::Selection::cursor(offset).into(), cx);
            });
        });
        cx.run_until_parked();
    };
    let at = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        workspace.read_with(cx, |workspace, cx| {
            let title = workspace.pane().read(cx).active_title().cloned();
            let position = workspace.position_status(cx);
            format!(
                "{} {}",
                title.unwrap_or_default(),
                position.unwrap_or_default()
            )
        })
    };
    let can = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        cx.update(|window, cx| {
            let back = window.is_action_available(&GoBack, cx);
            (back, window.is_action_available(&GoForward, cx))
        })
    };
    let press = |what: &'static str, cx: &mut gpui::VisualTestContext| {
        let at = cx.debug_bounds(what).expect(what).center();
        cx.simulate_click(at, Modifiers::default());
    };

    // Nowhere to go; and a few lines down is still the same place.
    open("a.txt", cx);
    assert_eq!(can(cx), (false, false));
    move_to(4, cx);
    assert_eq!(can(cx), (false, false));
    press("title-go-back", cx);
    assert_eq!(at(cx), "a.txt 4:1");
    // A jump, and another file.
    move_to(201, cx);
    assert_eq!(can(cx), (true, false));
    open("b.txt", cx);

    cx.simulate_keystrokes("ctrl--");
    assert_eq!(at(cx), "a.txt 201:1");
    assert_eq!(can(cx), (true, true));
    cx.simulate_keystrokes("ctrl--");
    assert_eq!(at(cx), "a.txt 4:1");
    assert_eq!(can(cx), (false, true));
    cx.simulate_keystrokes("ctrl--");
    assert_eq!(at(cx), "a.txt 4:1");
    cx.simulate_keystrokes("ctrl-shift--");
    assert_eq!(at(cx), "a.txt 201:1");
    // The buttons do the same.
    press("title-go-forward", cx);
    assert_eq!(at(cx), "b.txt 1:1");
    assert_eq!(can(cx), (true, false));
    press("title-go-back", cx);
    assert_eq!(at(cx), "a.txt 201:1");
    says_what_it_does("title-go-forward", "Go Forward", cx);

    // Somewhere new: no way forward any more. A file that was closed is opened again.
    open("c.txt", cx);
    assert_eq!(can(cx), (true, false));
    open("a.txt", cx);
    cx.dispatch_action(CloseActiveTab);
    assert_eq!(at(cx), "b.txt 1:1");
    cx.simulate_keystrokes("ctrl--");
    assert_eq!(at(cx), "a.txt 201:1");

    // One that is gone is passed over: c, which was before this, and with it the place
    // that is the one the user is at.
    std::fs::remove_file(root.join("c.txt")).unwrap();
    cx.simulate_keystrokes("ctrl--");
    assert_eq!(at(cx), "a.txt 4:1");
    assert_eq!(can(cx), (false, true));
}

#[gpui::test]
fn the_filter_of_the_explorer_shows_the_files_with_a_name_and_their_folders(
    cx: &mut TestAppContext,
) {
    let files = [
        "docs/Math.md",
        "docs/notes.md",
        "src/main.rs",
        "src/util/deep/math.rs",
        "src/util/text.rs",
        "readme.md",
    ];
    let folder = TestFolder::new("explorer-filter", &files);
    let (workspace, cx) = open_workspace(cx);
    let explorer = explorer_of(&workspace, cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap()
    });
    // The files are listed on a thread of their own.
    for _ in 0..400 {
        cx.run_until_parked();
        let listed = workspace.read_with(cx, |workspace, _| {
            workspace
                .file_index
                .as_ref()
                .map(|index| index.files().len())
        });
        if listed == Some(files.len()) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
        cx.executor().advance_clock(project::WATCH_INTERVAL);
    }
    // One folder open, as the user left it.
    cx.simulate_click(explorer_row(1), gpui::Modifiers::default());
    let before = ["docs/", "src/", "  util/", "  main.rs", "readme.md"];
    assert_eq!(explorer_rows(&explorer, cx), before);
    let state = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        explorer.read_with(cx, |explorer, cx| {
            let selected = explorer.selected_label(cx);
            (explorer.filter().to_owned(), selected.unwrap_or_default())
        })
    };

    // Typed in the field: the files with it in their name, whichever its case, also in
    // folders that were never opened, under the folders that lead to them.
    let field = cx.debug_bounds("explorer-filter").unwrap();
    cx.simulate_click(field.center(), gpui::Modifiers::default());
    cx.simulate_input("math");
    let found = [
        "docs/",
        "  Math.md",
        "src/",
        "  util/",
        "    deep/",
        "      math.rs",
    ];
    assert_eq!(explorer_rows(&explorer, cx), found);
    cx.simulate_input("x");
    assert!(explorer_rows(&explorer, cx).is_empty());
    cx.simulate_keystrokes("backspace");
    assert_eq!(explorer_rows(&explorer, cx), found);

    // The keyboard goes through what is shown, from the field, and enter opens a file.
    cx.simulate_keystrokes("down");
    assert_eq!(state(cx), ("math".to_owned(), "docs/".to_owned()));
    cx.simulate_keystrokes("down down up down");
    assert_eq!(state(cx).1, "src/");
    cx.simulate_keystrokes("down down down down");
    assert_eq!(state(cx).1, "math.rs");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    let title = workspace.read_with(cx, |workspace, cx| {
        workspace.pane().read(cx).active_title().cloned()
    });
    assert_eq!(title.unwrap().as_ref(), "math.rs");
    assert_eq!(explorer_rows(&explorer, cx), found);

    // Escape, in the field, clears it: the tree is as it was.
    let field = cx.debug_bounds("explorer-filter").unwrap();
    cx.simulate_click(field.center(), gpui::Modifiers::default());
    cx.simulate_keystrokes("escape");
    assert_eq!(state(cx).0, "");
    assert_eq!(explorer_rows(&explorer, cx), before);
    // And it can be typed in again.
    let field = cx.debug_bounds("explorer-filter").unwrap();
    cx.simulate_click(field.center(), gpui::Modifiers::default());
    cx.simulate_input("READ");
    assert_eq!(explorer_rows(&explorer, cx), ["readme.md"]);
}

#[gpui::test]
fn the_panels_of_the_rail_are_put_in_order_by_dragging_them(cx: &mut TestAppContext) {
    let sessions = TestFolder::new("rail-order", &[]);
    cx.update(|cx| cx.set_global(SessionStore(sessions.0.clone())));
    let (workspace, cx) = open_workspace(cx);
    let register = |ids: &[&'static str], cx: &mut gpui::VisualTestContext| {
        cx.update(|_, cx| {
            let panels = cx.default_global::<SidePanelRegistry>();
            let build = |_, _: &mut Window, cx: &mut App| cx.new(|_| gpui::Empty).into();
            for id in ids {
                let icon = PanelIcon::Owner {
                    id: "acme".into(),
                    name: "Acme Tools".into(),
                };
                panels.register(*id, *id, icon, build).unwrap();
            }
            cx.refresh_windows();
        });
        cx.run_until_parked();
    };
    register(&["one", "two", "three"], cx);
    // What the rail has, top to bottom; `|` is the line, and `more` the entry of More.
    let rail = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        let height = cx.update(|window, _| window.viewport_size().height);
        workspace.read_with(cx, |workspace, cx| {
            let [built_in, of_plugins, hidden] = workspace.rail_panels(height, cx);
            let ids = |panels: &[SidePanel]| {
                let ids = panels.iter().map(|panel| panel.id.to_string());
                ids.collect::<Vec<_>>().join(" ")
            };
            let more = if hidden.is_empty() { "" } else { " more" };
            format!("{} | {}{more}", ids(&built_in), ids(&of_plugins))
        })
    };
    let middle = |what: &'static str, cx: &mut gpui::VisualTestContext| {
        cx.debug_bounds(what).expect(what).center()
    };
    let drag =
        |from: gpui::Point<Pixels>, to: gpui::Point<Pixels>, cx: &mut gpui::VisualTestContext| {
            cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::default());
            let near = from + point(px(0.0), px(10.0));
            cx.simulate_mouse_move(near, MouseButton::Left, Modifiers::default());
            cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::default());
            cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::default());
            cx.run_until_parked();
        };
    let entry = |id: &str| -> &'static str { format!("rail-entry-{id}").leak() };
    let drag_entry = |from: &str, to: &str, cx: &mut gpui::VisualTestContext| {
        let (from, to) = (middle(entry(from), cx), middle(entry(to), cx));
        drag(from, to, cx);
    };
    let active = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, _| {
            workspace.active_panel().cloned().unwrap()
        })
    };
    cx.simulate_resize(gpui::size(px(1200.0), px(900.0)));
    assert_eq!(rail(cx), "explorer search debug tests | one two three");

    // To another place of its group: up, and down. The panel shown is not changed.
    drag_entry("debug", "explorer", cx);
    assert_eq!(rail(cx), "debug explorer search tests | one two three");
    drag_entry("one", "three", cx);
    assert_eq!(rail(cx), "debug explorer search tests | two three one");
    assert_eq!(active(cx), "explorer");
    // Not across the line.
    drag_entry("tests", "two", cx);
    drag_entry("one", "debug", cx);
    assert_eq!(rail(cx), "debug explorer search tests | two three one");
    // A click still shows the panel.
    let at = middle(entry("search"), cx);
    cx.simulate_click(at, Modifiers::default());
    assert_eq!(active(cx), "search");

    // From More onto the rail: in a window with room for five and More.
    cx.simulate_resize(gpui::size(px(1200.0), px(530.0)));
    assert_eq!(rail(cx), "debug explorer search tests | two more");
    let at = middle(entry("more"), cx);
    cx.simulate_click(at, Modifiers::default());
    cx.run_until_parked();
    // Its rows are three and one.
    let (from, to) = (middle("menu-row-1", cx), middle(entry("two"), cx));
    drag(from, to, cx);
    assert_eq!(rail(cx), "debug explorer search tests | one more");
    assert!(workspace.read_with(cx, |workspace, _| workspace.header_menu.is_none()));

    // A panel under More that is shown has the last place while it is, and no longer.
    workspace.update(cx, |workspace, cx| {
        workspace.select_panel(&"three".into(), cx)
    });
    assert_eq!(rail(cx), "debug explorer search tests | three more");
    let at = middle(entry("debug"), cx);
    cx.simulate_click(at, Modifiers::default());
    assert_eq!(rail(cx), "debug explorer search tests | one more");
    cx.simulate_resize(gpui::size(px(1200.0), px(900.0)));
    assert_eq!(rail(cx), "debug explorer search tests | one two three");

    // The panel of a plugin installed since is the last of those of plugins.
    register(&["four"], cx);
    assert_eq!(rail(cx), "debug explorer search tests | one two three four");
    // Written for the next run, which reads it: also in another window of this one.
    let saved = xm_project::RailOrder::load(&sessions.0).unwrap();
    let expected = [
        "debug", "explorer", "search", "tests", "one", "two", "three",
    ];
    assert_eq!(saved.panels, expected);
    cx.update(|_, cx| {
        cx.remove_global::<crate::rail_order::RailOrder>();
        crate::rail_order::read_rail_order(cx);
    });
    assert_eq!(rail(cx), "debug explorer search tests | one two three four");
}

#[gpui::test]
fn tabs_that_do_not_fit_in_their_strip_are_scrolled_to(cx: &mut TestAppContext) {
    let names: Vec<String> = (0..14)
        .map(|at| format!("a-long-file-name-{at:02}.txt"))
        .collect();
    let files: Vec<&str> = names.iter().map(String::as_str).collect();
    let folder = TestFolder::new("tabs-scroll", &files);
    let root = folder.0.canonicalize().unwrap();
    let (workspace, cx) = open_new_window(cx);
    cx.simulate_resize(gpui::size(px(1000.0), px(700.0)));
    for name in &files {
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_file(root.join(name), window, cx)
        });
    }
    cx.run_until_parked();
    let bounds = |what: &str, cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        let what: &'static str = what.to_owned().leak();
        cx.debug_bounds(what).expect(what)
    };
    let tab =
        |at: usize, cx: &mut gpui::VisualTestContext| bounds(&format!("tab-{}", names[at]), cx);
    let is_inside = |inner: gpui::Bounds<Pixels>, outer: gpui::Bounds<Pixels>| {
        inner.left() >= outer.left() && inner.right() <= outer.right()
    };

    // They do not all fit. The last one, which is the active one, is in view, and so is the
    // button for a new one, after the tabs and inside the window.
    let row = bounds("pane-tabs", cx);
    let all = (0..names.len()).fold(px(0.0), |all, at| all + tab(at, cx).size.width);
    assert!(all > row.size.width, "{all:?} {row:?}");
    assert!(is_inside(tab(13, cx), row), "{:?} {row:?}", tab(13, cx));
    assert!(!is_inside(tab(0, cx), row));
    let button = bounds("pane-new-tab", cx);
    assert!(
        button.left() >= row.right() && button.right() <= px(1000.0),
        "{button:?}"
    );

    // The first one becomes active: it is scrolled to.
    let pane = workspace.read_with(cx, |workspace, _| workspace.pane().clone());
    pane.update(cx, |pane, cx| {
        pane.activate_tab(0);
        cx.notify();
    });
    assert!(is_inside(tab(0, cx), row), "{:?} {row:?}", tab(0, cx));
    assert_eq!(bounds("pane-new-tab", cx), button);

    // The wheel, or two fingers sideways, moves them; the button stays.
    let before = tab(0, cx).left();
    let scroll = |delta: gpui::Point<Pixels>, cx: &mut gpui::VisualTestContext| {
        cx.simulate_event(gpui::ScrollWheelEvent {
            position: row.center(),
            delta: gpui::ScrollDelta::Pixels(delta),
            ..Default::default()
        });
        cx.run_until_parked();
    };
    scroll(point(px(-150.0), px(0.0)), cx);
    assert_eq!(tab(0, cx).left(), before - px(150.0));
    scroll(point(px(0.0), px(-50.0)), cx);
    assert_eq!(tab(0, cx).left(), before - px(200.0));
    assert_eq!(bounds("pane-new-tab", cx), button);
    // A click on one that is partly in view shows it whole.
    let partly = (0..names.len()).find(|at| {
        let tab = tab(*at, cx);
        tab.left() < row.right() && tab.right() > row.right()
    });
    let partly = partly.expect("one is cut at the right");
    let at = point(tab(partly, cx).left() + px(6.0), row.center().y);
    cx.simulate_click(at, Modifiers::default());
    assert!(is_inside(tab(partly, cx), row));
}

#[gpui::test]
fn what_is_chosen_beside_the_tabs_is_remembered_with_the_folder(cx: &mut TestAppContext) {
    let sessions = TestFolder::new("chosen-run-sessions", &[]);
    let folder = TestFolder::new("chosen-run", &["cards.toml", "a.card"]);
    let real = folder.0.canonicalize().unwrap();
    let file = real.join(USER_RUN_FILE);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let text = "[[compound]]\nname = \"All\"\nruns = [\"Deal\", \"Wait\"]\n";
    std::fs::write(&file, text).unwrap();
    cx.update(|cx| cx.set_global(SessionStore(sessions.0.clone())));
    let (workspace, cx) = open_workspace(cx);
    cx.update(|_, cx| {
        let kinds = cx.default_global::<ProjectKindRegistry>();
        let cards = |name: &str| name == "cards.toml";
        kinds.register("cards", "deck", cards).unwrap();
        let all = cx.default_global::<RunConfigurations>();
        all.register("cards", vec!["deck".into()], |_, _| {})
            .unwrap();
    });
    // Opens the folder and waits for its project, which then has the configurations `ids`.
    let open = |ids: &[&str], cx: &mut gpui::VisualTestContext| {
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_folder(&real, window, cx).unwrap();
        });
        let start = std::time::Instant::now();
        loop {
            workspace.update(cx, |workspace, cx| {
                workspace.refresh_project_roots(cx);
                workspace.sync_run_roots(cx);
            });
            cx.run_until_parked();
            let found = workspace.read_with(cx, |workspace, _| {
                workspace.run_roots().any(|(owner, _)| owner == "cards")
            });
            if found {
                break;
            }
            assert!(start.elapsed() < std::time::Duration::from_secs(20));
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        cx.update(|_, cx| {
            let it = |id: &&str| RunConfiguration {
                id: id.to_lowercase(),
                label: id.to_string(),
                program: "sleep".into(),
                args: vec!["30".into()],
                cwd: None,
                env: Vec::new(),
                debug: None,
            };
            let said = ids.iter().map(it).collect();
            assert!(
                cx.global_mut::<RunConfigurations>()
                    .set("cards", &real, said)
            );
        });
    };
    let chosen = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        workspace.read_with(cx, |workspace, cx| workspace.chosen_run(cx).unwrap().1)
    };
    let close = |cx: &mut gpui::VisualTestContext| {
        cx.dispatch_action(CloseFolder);
        cx.run_until_parked();
        assert!(workspace.read_with(cx, |workspace, _| workspace.project().is_none()));
    };
    let choose = |choice: RunChoice, cx: &mut gpui::VisualTestContext| {
        workspace.update(cx, |workspace, cx| workspace.choose_run(choice, cx));
    };

    // The first there is, until another is chosen; that one is there when the folder is
    // opened again.
    open(&["Deal", "Wait"], cx);
    assert_eq!(chosen(cx), "All");
    let wait = RunChoice::Configuration {
        owner: "cards".into(),
        root: real.clone(),
        id: "wait".into(),
    };
    choose(wait, cx);
    assert_eq!(chosen(cx), "Wait");
    close(cx);
    open(&["Deal", "Wait"], cx);
    assert_eq!(chosen(cx), "Wait");

    // One that is not there any more: the first there is, and no error. It is not
    // forgotten: it is the one again once it is back.
    close(cx);
    open(&["Deal"], cx);
    assert_eq!(chosen(cx), "All");
    let said = cx.update(|_, cx| NotificationCenter::global(cx).read(cx).shown().count());
    assert_eq!(said, 0);
    close(cx);
    open(&["Deal", "Wait"], cx);
    assert_eq!(chosen(cx), "Wait");

    // A compound, which is not the first once another is.
    std::fs::write(
        &file,
        format!("{text}[[compound]]\nname = \"Both\"\nruns = [\"Deal\"]\n"),
    )
    .unwrap();
    close(cx);
    open(&["Deal", "Wait"], cx);
    choose(RunChoice::Compound("Both".into()), cx);
    close(cx);
    open(&["Deal", "Wait"], cx);
    assert_eq!(chosen(cx), "Both");
}

#[gpui::test]
fn the_title_bar_has_a_main_menu_and_window_buttons_where_the_system_has_none(
    cx: &mut TestAppContext,
) {
    let (workspace, cx) = open_workspace(cx);
    cx.simulate_resize(gpui::size(px(1200.0), px(700.0)));
    cx.run_until_parked();
    // As on macOS, which the tests run on: the system has them.
    let there = |what: &'static str, cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        cx.debug_bounds(what)
    };
    for own in [
        "title-main-menu",
        "title-minimise",
        "title-maximise",
        "title-close",
    ] {
        assert_eq!(there(own, cx), None, "{own}");
    }
    let field = there("title-search", cx).unwrap();

    // As elsewhere, with the menus the binary gives.
    let recent = gpui::Menu {
        name: "Open Recent".into(),
        items: vec![gpui::MenuItem::action("Clear Recent", ClearRecent)],
    };
    let file = gpui::Menu {
        name: "File".into(),
        items: vec![
            gpui::MenuItem::action("New File", NewTab),
            gpui::MenuItem::separator(),
            gpui::MenuItem::submenu(recent),
        ],
    };
    let view = gpui::Menu {
        name: "View".into(),
        items: vec![gpui::MenuItem::action("Toggle Side Panel", ToggleSideDock)],
    };
    workspace.update(cx, |workspace, cx| {
        workspace.own_title_controls = true;
        workspace.test_main_menus = Some(vec![file.owned(), view.owned()]);
        cx.notify();
    });
    // The menu button at the left, before the arrows; the field where it was; after the
    // buttons of the docks, minimise, maximise and close, at the right.
    let menu = there("title-main-menu", cx).unwrap();
    assert!(menu.left() < px(20.0) && menu.right() <= there("title-go-back", cx).unwrap().left());
    assert_eq!(there("title-search", cx), Some(field));
    let dock = there("title-side-dock", cx).unwrap();
    let minimise = there("title-minimise", cx).unwrap();
    let maximise = there("title-maximise", cx).unwrap();
    let close = there("title-close", cx).unwrap();
    assert!(field.right() <= dock.left() && dock.right() <= minimise.left());
    assert!(minimise.right() <= maximise.left() && maximise.right() <= close.left());
    assert!(
        close.right() <= px(1200.0) && close.right() > px(1170.0),
        "{close:?}"
    );

    // The button gives the menus; one chosen, its commands; a submenu, its own.
    let labels = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        workspace.read_with(cx, |workspace, cx| {
            let menu = workspace.header_menu.as_ref();
            menu.map(|(menu, _)| menu.read(cx).labels())
        })
    };
    cx.simulate_click(menu.center(), Modifiers::default());
    assert_eq!(labels(cx).unwrap(), ["File", "View"]);
    cx.simulate_keystrokes("down enter");
    assert_eq!(labels(cx).unwrap(), ["New File", "Open Recent  ›"]);
    cx.simulate_keystrokes("down down enter");
    assert_eq!(labels(cx).unwrap(), ["Clear Recent"]);
    cx.simulate_keystrokes("escape");
    assert_eq!(labels(cx), None);
    // A command is done, and the menu is gone.
    let shown = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        workspace.read_with(cx, |workspace, _| workspace.side_dock.is_visible())
    };
    assert!(shown(cx));
    cx.simulate_click(menu.center(), Modifiers::default());
    cx.simulate_keystrokes("down down enter");
    assert_eq!(labels(cx).unwrap(), ["Toggle Side Panel"]);
    cx.simulate_keystrokes("down enter");
    assert!(!shown(cx));
    assert_eq!(labels(cx), None);

    // Close closes the window. (The test platform cannot minimise or maximise one.)
    assert_eq!(cx.update(|_, cx| cx.windows().len()), 1);
    // On the press: the window is not there for the release.
    cx.simulate_mouse_down(close.center(), MouseButton::Left, Modifiers::default());
    cx.run_until_parked();
    assert_eq!(cx.cx.update(|cx| cx.windows().len()), 0);
}

/// How long an answer of [`SlowFiles`] takes, unless it is told otherwise.
const SLOW: std::time::Duration = std::time::Duration::from_millis(100);

/// The files of the disk, with every answer a while later than it was asked for: [`SLOW`],
/// or for a write the first of `writes`, which then goes.
struct SlowFiles {
    executor: gpui::BackgroundExecutor,
    writes: std::sync::Mutex<Vec<std::time::Duration>>,
    /// Whether they are as those of another machine: nothing of theirs can be held here.
    elsewhere: bool,
}

impl SlowFiles {
    fn later<T: 'static>(
        &self,
        wait: std::time::Duration,
        answer: xm_project::FileTask<T>,
    ) -> xm_project::FileTask<T> {
        let wait = self.executor.timer(wait);
        Box::pin(async move {
            wait.await;
            answer.await
        })
    }
}

impl xm_project::Files for SlowFiles {
    fn list(
        &self,
        path: &std::path::Path,
    ) -> xm_project::FileTask<std::io::Result<Vec<xm_project::Listed>>> {
        self.later(SLOW, xm_project::LocalFiles.list(path))
    }

    fn real_path(
        &self,
        path: &std::path::Path,
    ) -> xm_project::FileTask<std::io::Result<std::path::PathBuf>> {
        self.later(SLOW, xm_project::LocalFiles.real_path(path))
    }

    fn read(
        &self,
        path: &std::path::Path,
        limit: u64,
    ) -> xm_project::FileTask<Result<Vec<u8>, xm_project::OpenError>> {
        self.later(SLOW, xm_project::LocalFiles.read(path, limit))
    }

    fn write(
        &self,
        path: &std::path::Path,
        bytes: Vec<u8>,
    ) -> xm_project::FileTask<std::io::Result<()>> {
        let mut writes = self.writes.lock().unwrap();
        let wait = if writes.is_empty() {
            SLOW
        } else {
            writes.remove(0)
        };
        self.later(wait, xm_project::LocalFiles.write(path, bytes))
    }

    fn stamp(&self, path: &std::path::Path) -> xm_project::FileTask<Option<xm_project::FileStamp>> {
        self.later(SLOW, xm_project::LocalFiles.stamp(path))
    }

    fn create(
        &self,
        path: &std::path::Path,
        directory: bool,
    ) -> xm_project::FileTask<std::io::Result<()>> {
        self.later(SLOW, xm_project::LocalFiles.create(path, directory))
    }

    fn rename(
        &self,
        from: &std::path::Path,
        to: &std::path::Path,
    ) -> xm_project::FileTask<std::io::Result<()>> {
        self.later(SLOW, xm_project::LocalFiles.rename(from, to))
    }

    fn is_local(&self) -> bool {
        !self.elsewhere
    }

    // A folder of their own, as another machine has.
    fn holding_folder(&self) -> PathBuf {
        match self.elsewhere {
            true => std::env::temp_dir()
                .join("there")
                .join(xm_project::holding_name()),
            false => xm_project::LocalFiles.holding_folder(),
        }
    }

    // There is no Trash here, as on another machine.
    fn delete(
        &self,
        path: &std::path::Path,
        how: xm_project::Delete,
    ) -> xm_project::FileTask<std::io::Result<()>> {
        // What is given up there is deleted on a thread of its own, where the clock of a
        // test does not tick.
        match self.elsewhere {
            true => xm_project::LocalFiles.delete(path, how),
            false => self.later(SLOW, xm_project::LocalFiles.delete(path, how)),
        }
    }
}

/// Makes the window work on files that are slow, whose writes take as long as `writes` say.
fn use_slow_files(workspace: &Entity<Workspace>, writes: &[u64], cx: &mut gpui::VisualTestContext) {
    let writes = writes.iter().copied().map(std::time::Duration::from_millis);
    let files = SlowFiles {
        executor: cx.executor(),
        writes: std::sync::Mutex::new(writes.collect()),
        elsewhere: false,
    };
    workspace.update(cx, |workspace, _| {
        workspace.set_files(std::sync::Arc::new(files))
    });
}

/// Lets `ms` milliseconds go by, in steps short enough for one request to follow another.
fn pass_time(ms: u64, cx: &mut gpui::VisualTestContext) {
    for _ in 0..ms / 50 {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(50));
        cx.run_until_parked();
    }
}

/// The titles of the tabs of the pane in use, and what the active one says if it shows a
/// message in place of a file.
fn tabs_and_message(
    workspace: &Entity<Workspace>,
    cx: &mut gpui::VisualTestContext,
) -> (Vec<String>, Option<String>) {
    workspace.read_with(cx, |workspace, cx| {
        let pane = workspace.area.pane.read(cx);
        let title = |index| pane.title(index).unwrap().to_string();
        let message = pane.active_view().cloned();
        let message = message.and_then(|view| view.downcast::<FileMessage>().ok());
        (
            (0..pane.tab_count()).map(title).collect(),
            message.map(|message| message.read(cx).message().to_string()),
        )
    })
}

#[gpui::test]
fn a_file_that_takes_long_to_read_opens_without_waiting_for_it(cx: &mut TestAppContext) {
    let folder = TestFolder::new("slow-open", &["a.txt", "b.txt", "c.txt"]);
    let root = std::fs::canonicalize(&folder.0).unwrap();
    std::fs::write(root.join("a.txt"), "one\n").unwrap();
    let (workspace, cx) = open_workspace(cx);
    use_slow_files(&workspace, &[], cx);
    let open = |name: &str, cx: &mut gpui::VisualTestContext| {
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_file(root.join(name), window, cx)
        });
        cx.run_until_parked();
    };
    let titles = |names: &[&str]| names.iter().map(ToString::to_string).collect::<Vec<_>>();

    // The tab is there at once and says that the file is on its way.
    open("a.txt", cx);
    let opening = Some("Opening…".to_string());
    assert_eq!(
        tabs_and_message(&workspace, cx),
        (titles(&["Untitled-1", "a.txt"]), opening.clone())
    );
    // Asked for again meanwhile, it is not opened twice.
    open("a.txt", cx);
    assert_eq!(tabs_and_message(&workspace, cx).0.len(), 2);
    // When it is read the tab shows it, where it was.
    pass_time(300, cx);
    assert_eq!(
        tabs_and_message(&workspace, cx),
        (titles(&["Untitled-1", "a.txt"]), None)
    );
    assert_eq!(editors_state(&workspace, cx), [("one\n".to_string(), 0)]);

    // The user went to another tab while it was read: they stay there.
    open("b.txt", cx);
    cx.simulate_keystrokes("ctrl-shift-tab");
    pass_time(300, cx);
    assert_eq!(
        tabs_and_message(&workspace, cx).0,
        titles(&["Untitled-1", "a.txt", "b.txt"])
    );
    assert_eq!(editors_state(&workspace, cx)[0].0, "one\n");
    cx.simulate_keystrokes("ctrl-tab");
    assert_eq!(editors_state(&workspace, cx)[0].0, "");

    // Its tab is closed while it is read: the file is not shown when it comes.
    open("c.txt", cx);
    cx.simulate_keystrokes("cmd-w");
    pass_time(300, cx);
    assert_eq!(
        tabs_and_message(&workspace, cx).0,
        titles(&["Untitled-1", "a.txt", "b.txt"])
    );
    assert_eq!(workspace.read_with(cx, |it, _| it.open_files.len()), 2);

    // A file that cannot be read says why in the tab that waited for it.
    open("none.txt", cx);
    pass_time(300, cx);
    let message = tabs_and_message(&workspace, cx).1.unwrap();
    assert!(message.starts_with("This file could not be read"));

    // The window is closed while a file is read.
    cx.simulate_keystrokes("cmd-w");
    open("c.txt", cx);
    cx.update(|window, _| window.remove_window());
    pass_time(300, cx);
}

#[gpui::test]
fn two_saves_of_a_file_reach_it_in_the_order_they_were_asked_for(cx: &mut TestAppContext) {
    let folder = TestFolder::new("slow-save", &["a.txt"]);
    let path = std::fs::canonicalize(&folder.0).unwrap().join("a.txt");
    std::fs::write(&path, "zero\n").unwrap();
    let (workspace, cx) = open_workspace(cx);
    cx.simulate_keystrokes("cmd-w");
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_file(&path, window, cx)
    });
    // The first write takes longer than the second would.
    use_slow_files(&workspace, &[300, 100], cx);
    let on_disk = || std::fs::read_to_string(&path).unwrap();

    cx.simulate_input("a");
    cx.simulate_keystrokes("cmd-s");
    cx.simulate_input("b");
    cx.simulate_keystrokes("cmd-s");
    // Nothing waited for either, and the second does not get there first.
    assert_eq!(editors_state(&workspace, cx)[0].0, "abzero\n");
    pass_time(200, cx);
    assert_eq!(on_disk(), "zero\n");
    // The first is written: what was typed after it was asked for is not saved yet.
    pass_time(250, cx);
    assert_eq!(on_disk(), "azero\n");
    assert_eq!(modified_marks(&workspace, cx), [true]);
    pass_time(400, cx);
    assert_eq!(on_disk(), "abzero\n");
    assert_eq!(modified_marks(&workspace, cx), [false]);

    // While it is being saved, what the file has is not taken for the work of another
    // program, and what is typed meanwhile stays.
    cx.simulate_input("c");
    cx.simulate_keystrokes("cmd-s");
    cx.simulate_input("d");
    pass_time(150, cx);
    cx.deactivate_window();
    cx.update(|window, _| window.activate_window());
    pass_time(600, cx);
    assert!(!cx.has_pending_prompt());
    assert_eq!(on_disk(), "abczero\n");
    assert_eq!(editors_state(&workspace, cx)[0].0, "abcdzero\n");
    assert_eq!(modified_marks(&workspace, cx), [true]);
}

#[gpui::test]
fn a_folder_that_takes_long_to_list_says_so_and_the_window_goes_on(cx: &mut TestAppContext) {
    let folder = TestFolder::new(
        "slow-tree",
        &[
            "docs/guide.md",
            "src/deep/file.rs",
            "src/main.rs",
            "readme.md",
        ],
    );
    let (workspace, cx) = open_workspace(cx);
    let explorer = explorer_of(&workspace, cx);
    use_slow_files(&workspace, &[], cx);
    let click_row = |index, cx: &mut gpui::VisualTestContext| {
        cx.simulate_click(explorer_row(index), gpui::Modifiers::default());
    };

    // The folder is open at once, and its tree says that it is on its way.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap()
    });
    assert_eq!(explorer_rows(&explorer, cx), ["(loading)"]);
    pass_time(100, cx);
    assert_eq!(explorer_rows(&explorer, cx), ["docs/", "src/", "readme.md"]);

    // So does a directory that is expanded, and another can be meanwhile: neither waits
    // for the other.
    click_row(1, cx);
    assert_eq!(
        explorer_rows(&explorer, cx),
        ["docs/", "src/", "  (loading)", "readme.md"]
    );
    click_row(0, cx);
    let both = ["docs/", "  (loading)", "src/", "  (loading)", "readme.md"];
    assert_eq!(explorer_rows(&explorer, cx), both);
    // Collapsed and expanded again while it is read, it is not asked for twice.
    click_row(0, cx);
    click_row(0, cx);
    assert_eq!(explorer_rows(&explorer, cx), both);
    pass_time(100, cx);
    assert_eq!(
        explorer_rows(&explorer, cx),
        [
            "docs/",
            "  guide.md",
            "src/",
            "  deep/",
            "  main.rs",
            "readme.md"
        ]
    );

    // The window is closed while a directory is read.
    click_row(3, cx);
    cx.update(|window, _| window.remove_window());
    pass_time(300, cx);
}

#[gpui::test]
fn an_entry_of_slow_files_is_revealed_and_followed_once_the_tree_has_it(cx: &mut TestAppContext) {
    use std::{cell::RefCell, rc::Rc};
    let folder = TestFolder::new("slow-reveal", &["src/deep/file.rs", "readme.md"]);
    let (workspace, cx) = open_workspace(cx);
    let explorer = explorer_of(&workspace, cx);
    use_slow_files(&workspace, &[], cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap()
    });
    pass_time(100, cx);
    assert_eq!(explorer_rows(&explorer, cx), ["src/", "readme.md"]);
    let selected = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        explorer.read_with(cx, |explorer, cx| explorer.selected_label(cx))
    };

    // Reveal Active File: two folders on the way were never read. Nothing waits for
    // them; the file is selected when both have answered.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_file(folder.0.join("src/deep/file.rs"), window, cx);
    });
    pass_time(100, cx);
    cx.dispatch_action(crate::RevealActiveFile);
    assert_eq!(selected(cx), None);
    pass_time(300, cx);
    assert_eq!(selected(cx).as_deref(), Some("file.rs"));
    let deep = ["src/", "  deep/", "    file.rs", "readme.md"];
    assert_eq!(explorer_rows(&explorer, cx), deep);

    // A file that came while the tree is read again is given when the tree has it; one
    // that is not there is given never, and is not waited for.
    std::fs::write(folder.0.join("src/new.rs"), "").unwrap();
    let given = Rc::new(RefCell::new(Vec::new()));
    // As the project spells its folder.
    let root = workspace.read_with(cx, |workspace, _| {
        let project = workspace.project().unwrap();
        project.entry(project.root()).path().to_path_buf()
    });
    workspace.update(cx, |workspace, cx| {
        workspace.refresh_project(cx);
        for name in ["src/new.rs", "src/none.rs", "none/at/all.rs"] {
            let given = given.clone();
            workspace.when_entry(&root.join(name), cx, move |_, _, _| {
                given.borrow_mut().push(name);
            });
        }
    });
    assert!(given.borrow().is_empty());
    pass_time(300, cx);
    assert_eq!(*given.borrow(), ["src/new.rs"]);
    assert!(workspace.read_with(cx, |workspace, _| workspace.wanted_entries.is_empty()));
}

#[gpui::test]
fn refreshing_the_tree_asks_for_its_open_folders_at_once(cx: &mut TestAppContext) {
    let names = ["a", "b", "c", "d", "e"];
    let files = names.map(|name| format!("{name}/old.txt"));
    let folder = TestFolder::new("slow-refresh", &files.each_ref().map(String::as_str));
    let (workspace, cx) = open_workspace(cx);
    let explorer = explorer_of(&workspace, cx);
    use_slow_files(&workspace, &[], cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap()
    });
    pass_time(100, cx);
    // From the last one up, so that the rows above stay where they are.
    for index in (0..names.len()).rev() {
        cx.simulate_click(explorer_row(index), gpui::Modifiers::default());
    }
    pass_time(100, cx);
    let rows = |file: &str| {
        let rows = names.map(|name| [format!("{name}/"), format!("  {file}")]);
        rows.into_iter().flatten().collect::<Vec<_>>()
    };
    assert_eq!(explorer_rows(&explorer, cx), rows("old.txt"));

    for name in names {
        std::fs::rename(
            folder.0.join(name).join("old.txt"),
            folder.0.join(name).join("new.txt"),
        )
        .unwrap();
    }
    workspace.update(cx, |workspace, cx| workspace.refresh_project(cx));
    // The tree shows what it had until the answers come.
    assert_eq!(explorer_rows(&explorer, cx), rows("old.txt"));
    // Six folders, each as long to answer as any: one after another would take three times
    // this. (Twice one answer, as the folder's watcher may have asked just before.)
    pass_time(200, cx);
    assert_eq!(explorer_rows(&explorer, cx), rows("new.txt"));
}

#[gpui::test]
fn creating_and_deleting_do_not_wait_and_a_place_with_no_trash_says_so(cx: &mut TestAppContext) {
    let folder = TestFolder::new("slow-create", &["src/main.rs", "readme.md"]);
    let (workspace, cx) = open_workspace(cx);
    let explorer = explorer_of(&workspace, cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap()
    });
    assert_eq!(explorer_rows(&explorer, cx), ["src/", "readme.md"]);
    use_slow_files(&workspace, &[], cx);

    // Enter asks for the file and the field stays until the answer comes; a second Enter
    // meanwhile asks for nothing.
    cx.dispatch_action(NewFile);
    cx.simulate_input("notes.txt");
    cx.simulate_keystrokes("enter enter");
    assert!(explorer_rows(&explorer, cx).contains(&"[notes.txt]".to_string()));
    assert!(!folder.0.join("notes.txt").exists());
    pass_time(300, cx);
    assert!(folder.0.join("notes.txt").is_file());
    assert_eq!(
        explorer_rows(&explorer, cx),
        ["src/", "notes.txt", "readme.md"]
    );
    assert_eq!(active_tab(&workspace, cx).0, "notes.txt");
    let selected = explorer.read_with(cx, |explorer, cx| explorer.selected_label(cx));
    assert_eq!(selected.as_deref(), Some("notes.txt"));

    // Something of that name is there by the time it is asked: it is left as it is, and
    // the field says why.
    cx.dispatch_action(NewFile);
    cx.simulate_input("late.txt");
    std::fs::write(folder.0.join("late.txt"), "kept").unwrap();
    cx.simulate_keystrokes("enter");
    pass_time(300, cx);
    let rows = explorer_rows(&explorer, cx);
    assert!(rows.iter().any(|row| row.starts_with("! ")), "{rows:?}");
    assert_eq!(
        std::fs::read_to_string(folder.0.join("late.txt")).unwrap(),
        "kept"
    );
    cx.simulate_keystrokes("escape");

    // These files have no Trash: the question says that the deletion is for good.
    let rows = explorer_rows(&explorer, cx);
    let readme = rows.iter().position(|row| row == "readme.md").unwrap();
    cx.simulate_click(explorer_row(readme), Modifiers::default());
    cx.dispatch_action(DeleteEntry);
    let (message, detail) = cx.pending_prompt().unwrap();
    assert_eq!(message, "Delete 'readme.md' permanently?");
    assert_eq!(detail, "There is no Trash here: it cannot be put back.");
    cx.simulate_prompt_answer("Delete");
    cx.run_until_parked();
    assert!(folder.0.join("readme.md").exists());
    pass_time(300, cx);
    assert!(!folder.0.join("readme.md").exists());
    assert!(!explorer_rows(&explorer, cx).contains(&"readme.md".to_string()));

    // The window is closed while a folder is being made.
    cx.dispatch_action(NewFolder);
    cx.simulate_input("later");
    cx.simulate_keystrokes("enter");
    cx.update(|window, _| window.remove_window());
    pass_time(300, cx);
}

/// Something ssh asks while it connects to `ana@build:2222`.
fn ssh_question(text: &str, kind: xm_ssh::QuestionKind) -> xm_ssh::Question {
    xm_ssh::Question {
        text: text.to_owned(),
        machine: xm_ssh::Destination::parse("ana@build:2222").unwrap(),
        kind,
    }
}

#[gpui::test]
fn what_ssh_asks_is_shown_over_the_window_and_what_is_typed_is_hidden(cx: &mut TestAppContext) {
    use xm_ssh::QuestionKind::{Secret, YesOrNo};
    let (workspace, cx) = open_workspace(cx);
    let ask = |text: &str, kind, cx: &mut gpui::VisualTestContext| {
        let question = ssh_question(text, kind);
        let answered = workspace.update_in(cx, |workspace, window, cx| {
            workspace.ask_ssh(question, window, cx)
        });
        cx.run_until_parked();
        answered
    };
    let shown = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        workspace.read_with(cx, |workspace, _| workspace.ssh_question_shown())
    };
    let click = |name: &'static str, cx: &mut gpui::VisualTestContext| {
        let button = cx.debug_bounds(name).expect("the button is drawn");
        cx.simulate_click(button.center(), Modifiers::default());
    };
    cx.simulate_input("text");

    // A secret: it has the keyboard, and what is typed is counted and goes nowhere else.
    let password = "ana@build's password: ";
    let answered = ask(password, Secret, cx);
    assert!(cx.debug_bounds("ssh-question").is_some() && cx.debug_bounds("ssh-secret").is_some());
    cx.simulate_input("s3cret");
    assert_eq!(shown(cx), Some((password.to_owned(), 6)));
    cx.simulate_keystrokes("backspace");
    cx.write_to_clipboard(gpui::ClipboardItem::new_string("XY\n".into()));
    cx.simulate_keystrokes("cmd-v cmd-a cmd-z");
    assert_eq!(shown(cx), Some((password.to_owned(), 7)));
    assert_eq!(editors_state(&workspace, cx)[0].0, "text");
    assert!(answered.try_recv().is_err());
    // Enter gives it, the question goes, and the keyboard is the editor's again.
    cx.simulate_keystrokes("enter");
    assert_eq!(answered.try_recv(), Ok(Some("s3creXY".to_owned())));
    assert_eq!(shown(cx), None);
    cx.simulate_input("!");
    assert_eq!(editors_state(&workspace, cx)[0].0, "text!");

    // Its button gives it too; Cancel and Escape give up, whatever was typed.
    let answered = ask(password, Secret, cx);
    cx.simulate_input("abc");
    click("ssh-ok", cx);
    assert_eq!(answered.try_recv(), Ok(Some("abc".to_owned())));
    let answered = ask("Verification code: ", Secret, cx);
    cx.simulate_input("123");
    click("ssh-cancel", cx);
    assert_eq!(answered.try_recv(), Ok(None));
    let answered = ask("Enter passphrase for key '/home/ana/.ssh/id': ", Secret, cx);
    cx.simulate_input("abc");
    cx.simulate_keystrokes("escape");
    assert_eq!((answered.try_recv(), shown(cx)), (Ok(None), None));

    // A machine that is not known: the words of ssh, with the fingerprint, and yes or no.
    // Nothing is typed, and Enter trusts nothing.
    let unknown = "The authenticity of host 'build' can't be established.\n\
                   ED25519 key fingerprint is SHA256:abc.\n\
                   Are you sure you want to continue connecting (yes/no/[fingerprint])? ";
    let answered = ask(unknown, YesOrNo, cx);
    cx.simulate_input("yes");
    cx.simulate_keystrokes("enter");
    assert_eq!(shown(cx), Some((unknown.to_owned(), 0)));
    assert!(answered.try_recv().is_err());
    click("ssh-yes", cx);
    assert_eq!(answered.try_recv(), Ok(Some("yes".to_owned())));
    let answered = ask(unknown, YesOrNo, cx);
    click("ssh-no", cx);
    assert_eq!(answered.try_recv(), Ok(Some("no".to_owned())));
    let answered = ask(unknown, YesOrNo, cx);
    cx.simulate_keystrokes("escape");
    assert_eq!(answered.try_recv(), Ok(None));
    assert_eq!(editors_state(&workspace, cx)[0].0, "text!");

    // A question that comes while another is shown takes its place: the first is given up.
    let first = ask(password, Secret, cx);
    let second = ask(unknown, YesOrNo, cx);
    assert_eq!(first.try_recv(), Ok(None));
    click("ssh-yes", cx);
    assert_eq!(second.try_recv(), Ok(Some("yes".to_owned())));
}

#[gpui::test]
fn a_connection_made_on_another_thread_asks_in_its_window(cx: &mut TestAppContext) {
    let (workspace, cx) = open_workspace(cx);
    let question = ssh_question("ana@build's password: ", xm_ssh::QuestionKind::Secret);
    // The thread that connects asks, and waits for the user.
    let asking = |cx: &mut gpui::VisualTestContext| {
        let mut answers = workspace.update_in(cx, |workspace, window, cx| {
            workspace.ssh_answers(window, cx)
        });
        let question = question.clone();
        std::thread::spawn(move || (answers(&question), answers(&question)))
    };
    let wait_for_question = |cx: &mut gpui::VisualTestContext| {
        for _ in 0..400 {
            cx.run_until_parked();
            if workspace.read_with(cx, |it, _| it.ssh_question_shown().is_some()) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("the question did not reach the window");
    };

    let thread = asking(cx);
    wait_for_question(cx);
    cx.simulate_input("one");
    cx.simulate_keystrokes("enter");
    // ssh asks again, as after a wrong password.
    wait_for_question(cx);
    cx.simulate_keystrokes("escape");
    assert_eq!(thread.join().unwrap(), (Some("one".to_owned()), None));

    // The window is closed while it asks: the connection is given up.
    let thread = asking(cx);
    wait_for_question(cx);
    cx.update(|window, _| window.remove_window());
    cx.run_until_parked();
    assert_eq!(thread.join().unwrap(), (None, None));
}

#[gpui::test]
fn renaming_and_moving_do_not_wait_for_slow_files(cx: &mut TestAppContext) {
    let folder = TestFolder::new("slow-rename", &["src/main.rs", "old.txt", "taken.txt"]);
    let (workspace, cx) = open_workspace(cx);
    let explorer = explorer_of(&workspace, cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap();
        // By the path the project has for it.
        let root = std::fs::canonicalize(&folder.0).unwrap();
        workspace.open_file(root.join("old.txt"), window, cx);
    });
    let rename = |from: &str, to: &str, cx: &mut gpui::VisualTestContext| {
        workspace.update_in(cx, |workspace, window, cx| {
            let project = workspace.project().unwrap();
            let named = |id: &&xm_project::EntryId| project.entry(**id).name() == from;
            let entry = *project.children(project.root()).iter().find(named).unwrap();
            let moved = workspace.rename_entry(entry, to, window, cx).unwrap();
            matches!(moved, crate::file_moves::Moved::Waiting(_))
        })
    };
    use_slow_files(&workspace, &[], cx);

    // Asked, and the window goes on: the file moves when the files answer. Its tab and
    // its row follow, with nothing put aside on this disk.
    assert!(rename("old.txt", "new.txt", cx));
    cx.run_until_parked();
    assert!(folder.0.join("old.txt").exists());
    assert_eq!(active_tab(&workspace, cx).0, "old.txt");
    pass_time(400, cx);
    assert!(folder.0.join("new.txt").exists() && !folder.0.join("old.txt").exists());
    assert_eq!(active_tab(&workspace, cx).0, "new.txt");
    assert_eq!(
        explorer_rows(&explorer, cx),
        ["src/", "new.txt", "taken.txt"]
    );
    assert_eq!(told(cx), [""; 0]);

    // Undo in the Explorer takes it back, and Redo makes it again, the same way: asked,
    // and done when the files answer.
    explorer.update_in(cx, |explorer, window, _| explorer.focus_tree(window));
    for (keys, now, then) in [
        ("cmd-z", "new.txt", "old.txt"),
        ("cmd-shift-z", "old.txt", "new.txt"),
    ] {
        cx.simulate_keystrokes(keys);
        cx.run_until_parked();
        assert!(folder.0.join(now).exists(), "{keys}");
        pass_time(400, cx);
        assert!(
            folder.0.join(then).exists() && !folder.0.join(now).exists(),
            "{keys}"
        );
        assert_eq!(active_tab(&workspace, cx).0, then);
        let rows = explorer_rows(&explorer, cx);
        assert_eq!(rows, ["src/", then, "taken.txt"]);
    }
    assert_eq!(told(cx), [""; 0]);

    // Something has that name by the time the files are asked: nothing is replaced, and
    // the user is told.
    std::fs::write(folder.0.join("late.txt"), "kept").unwrap();
    assert!(rename("new.txt", "late.txt", cx));
    pass_time(400, cx);
    assert!(folder.0.join("new.txt").exists());
    let kept = std::fs::read_to_string(folder.0.join("late.txt")).unwrap();
    assert_eq!(kept, "kept");
    let told = told(cx);
    assert!(
        told.len() == 1 && told[0].contains("'new.txt' could not be moved"),
        "{told:?}"
    );

    // The window is closed while a rename waits.
    assert!(rename("taken.txt", "last.txt", cx));
    cx.update(|window, _| window.remove_window());
    pass_time(400, cx);
}

#[gpui::test]
fn a_workspace_edit_is_planned_and_made_without_waiting_for_slow_files(cx: &mut TestAppContext) {
    use serde_json::{Value, json};
    let folder = TestFolder::new("slow-edit", &["a.txt", "b.txt"]);
    let root = std::fs::canonicalize(&folder.0).unwrap();
    std::fs::write(root.join("b.txt"), "two\n").unwrap();
    let (workspace, cx) = open_workspace(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap()
    });
    use_slow_files(&workspace, &[], cx);
    // A file gets another name, and one that is not open another text.
    let uri = |name: &str| format!("file://{}", root.join(name).display());
    let at = json!({"line": 0, "character": 0});
    let write = |name: &str| {
        let edits = json!([{"range": {"start": at, "end": at}, "newText": "new "}]);
        json!({"textDocument": {"uri": uri(name), "version": null}, "edits": edits})
    };
    let rename = json!({"kind": "rename", "oldUri": uri("a.txt"), "newUri": uri("c.txt")});
    let apply = |changes: Value, cx: &mut gpui::VisualTestContext| {
        let edit = xm_lsp::workspace_edit(json!({"documentChanges": changes})).unwrap();
        let server = crate::workspace_edit::NO_SERVER;
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.apply_workspace_edit(server, &edit, window, cx)
        })
    };
    let read = |name: &str| std::fs::read_to_string(root.join(name)).ok();

    // Asked, and nothing is made until the files have said what is there.
    let done = apply(json!([rename, write("b.txt")]), cx);
    cx.run_until_parked();
    assert_eq!(
        (read("c.txt"), read("b.txt").as_deref()),
        (None, Some("two\n"))
    );
    // Then they are asked to make it, which takes them as long again.
    pass_time(100, cx);
    assert_eq!(
        (read("c.txt"), read("b.txt").as_deref()),
        (None, Some("two\n"))
    );
    pass_time(600, cx);
    assert_eq!(futures::FutureExt::now_or_never(done), Some(Ok(Ok(()))));
    assert_eq!(read("a.txt"), None);
    assert_eq!(read("c.txt").as_deref(), Some(""));
    assert_eq!(read("b.txt").as_deref(), Some("new two\n"));

    // What cannot be made is said when they have answered, and nothing is changed.
    let done = apply(json!([write("b.txt"), write("gone.txt")]), cx);
    pass_time(300, cx);
    let said = futures::FutureExt::now_or_never(done).unwrap().unwrap();
    assert!(said.unwrap_err().contains("gone.txt"));
    assert_eq!(told(cx).len(), 1);
    assert_eq!(read("b.txt").as_deref(), Some("new two\n"));

    // A file in a folder that is not there, with its text, and a file deleted: held for
    // Undo, which these files allow as they are of this machine.
    let create = json!({"kind": "create", "uri": uri("deep/er/d.txt")});
    let delete = json!({"kind": "delete", "uri": uri("c.txt")});
    let done = apply(json!([create, write("deep/er/d.txt"), delete]), cx);
    pass_time(1500, cx);
    assert_eq!(futures::FutureExt::now_or_never(done), Some(Ok(Ok(()))));
    assert_eq!(read("deep/er/d.txt").as_deref(), Some("new "));
    assert_eq!(read("c.txt"), None);

    // One step cannot be taken (something appears where a file is to go, after the plan):
    // what was done before it is taken back.
    let renames = json!([
        {"kind": "rename", "oldUri": uri("b.txt"), "newUri": uri("e.txt")},
        {"kind": "rename", "oldUri": uri("deep/er/d.txt"), "newUri": uri("f.txt")},
    ]);
    let done = apply(renames, cx);
    pass_time(150, cx);
    std::fs::write(root.join("f.txt"), "theirs").unwrap();
    pass_time(1500, cx);
    let said = futures::FutureExt::now_or_never(done).unwrap().unwrap();
    assert!(said.unwrap_err().contains("f.txt"));
    assert_eq!(read("b.txt").as_deref(), Some("new two\n"));
    assert_eq!(
        (read("e.txt"), read("f.txt").as_deref()),
        (None, Some("theirs"))
    );
    assert_eq!(read("deep/er/d.txt").as_deref(), Some("new "));

    // The files of another machine hold what is deleted in a folder of their own: Undo
    // puts it back from there, and a deletion that is forgotten is for good, as they
    // have no Trash.
    let executor = cx.executor();
    let there = SlowFiles {
        executor,
        writes: std::sync::Mutex::default(),
        elsewhere: true,
    };
    let held = xm_project::Files::holding_folder(&there);
    let _ = std::fs::remove_dir_all(&held);
    workspace.update(cx, |workspace, _| {
        workspace.set_files(std::sync::Arc::new(there))
    });
    let holds = |held: &std::path::Path| {
        let numbered = std::fs::read_dir(held).into_iter().flatten().flatten();
        numbered
            .filter(|it| it.path().join("b.txt").exists())
            .count()
    };
    let delete = || json!([{"kind": "delete", "uri": uri("b.txt")}]);
    let done = apply(delete(), cx);
    pass_time(2500, cx);
    assert_eq!(futures::FutureExt::now_or_never(done), Some(Ok(Ok(()))));
    assert_eq!((read("b.txt"), holds(&held)), (None, 1));
    let explorer = explorer_of(&workspace, cx);
    explorer.update_in(cx, |explorer, window, _| explorer.focus_tree(window));
    workspace.update_in(cx, |workspace, window, cx| {
        assert!(workspace.travel_workspace_edit(true, window, cx));
    });
    pass_time(2500, cx);
    assert_eq!(
        (read("b.txt").as_deref(), holds(&held)),
        (Some("new two\n"), 0)
    );
    let done = apply(delete(), cx);
    pass_time(2500, cx);
    assert_eq!(futures::FutureExt::now_or_never(done), Some(Ok(Ok(()))));
    assert_eq!(holds(&held), 1);
    workspace.update(cx, |workspace, _| workspace.forget_made_edits());
    // Asked for on a thread of its own.
    crate::finish_giving_up();
    assert_eq!((read("b.txt"), holds(&held)), (None, 0));
    std::fs::write(root.join("b.txt"), "new two\n").unwrap();

    // The window is closed while they are asked: nothing is made.
    let done = apply(json!([write("b.txt")]), cx);
    cx.update(|window, _| window.remove_window());
    pass_time(300, cx);
    assert!(matches!(
        futures::FutureExt::now_or_never(done),
        Some(Err(_))
    ));
    assert_eq!(read("b.txt").as_deref(), Some("new two\n"));
}

#[gpui::test]
fn a_workspace_edit_is_undone_and_redone_without_waiting_for_slow_files(cx: &mut TestAppContext) {
    use serde_json::json;
    let folder = TestFolder::new("slow-undo", &["a.txt", "b.txt"]);
    let root = std::fs::canonicalize(&folder.0).unwrap();
    std::fs::write(root.join("b.txt"), "two\n").unwrap();
    let (workspace, cx) = open_workspace(cx);
    let explorer = explorer_of(&workspace, cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap()
    });
    // A file gets another name, and one that is not open another text.
    let uri = |name: &str| format!("file://{}", root.join(name).display());
    let at = json!({"line": 0, "character": 0});
    let edits = json!([{"range": {"start": at, "end": at}, "newText": "new "}]);
    let changes = json!([
        {"kind": "rename", "oldUri": uri("a.txt"), "newUri": uri("c.txt")},
        {"textDocument": {"uri": uri("b.txt"), "version": null}, "edits": edits},
    ]);
    let edit = xm_lsp::workspace_edit(json!({"documentChanges": changes})).unwrap();
    let done = workspace.update_in(cx, |workspace, window, cx| {
        workspace.apply_workspace_edit(crate::workspace_edit::NO_SERVER, &edit, window, cx)
    });
    assert_eq!(applied(done), Ok(()));
    let state = || {
        let read = |name: &str| std::fs::read_to_string(root.join(name)).ok();
        (read("a.txt"), read("c.txt"), read("b.txt").unwrap())
    };
    let made = (None, Some(String::new()), "new two\n".to_string());
    let before = (Some(String::new()), None, "two\n".to_string());
    assert_eq!(state(), made);

    // Undo and Redo ask the files and the window goes on. A second one meanwhile does
    // nothing: there is one on its way.
    use_slow_files(&workspace, &[], cx);
    explorer.update_in(cx, |explorer, window, _| explorer.focus_tree(window));
    cx.simulate_keystrokes("cmd-z cmd-z");
    cx.run_until_parked();
    assert_eq!(state(), made);
    pass_time(1500, cx);
    assert_eq!(state(), before);
    assert_eq!(explorer_rows(&explorer, cx), ["a.txt", "b.txt"]);
    cx.simulate_keystrokes("cmd-shift-z cmd-shift-z");
    cx.run_until_parked();
    assert_eq!(state(), before);
    pass_time(1500, cx);
    assert_eq!(state(), made);
    assert_eq!(explorer_rows(&explorer, cx), ["b.txt", "c.txt"]);
    assert_eq!(told(cx), [""; 0]);

    // A file of it was written by someone else since: nothing is undone, in any file.
    std::fs::write(root.join("b.txt"), "theirs\n").unwrap();
    cx.simulate_keystrokes("cmd-z");
    pass_time(1500, cx);
    assert_eq!(state(), (None, Some(String::new()), "theirs\n".to_string()));
    let said = told(cx);
    assert!(
        said.len() == 1 && said[0].contains("Nothing was undone"),
        "{said:?}"
    );

    // The window is closed while an Undo is on its way.
    let done = workspace.update_in(cx, |workspace, window, cx| {
        workspace.apply_workspace_edit(crate::workspace_edit::NO_SERVER, &edit, window, cx)
    });
    pass_time(1500, cx);
    drop(done);
    cx.simulate_keystrokes("cmd-z");
    cx.update(|window, _| window.remove_window());
    pass_time(1500, cx);
}

#[gpui::test]
fn a_window_works_on_a_folder_of_another_machine(cx: &mut TestAppContext) {
    let folder = TestFolder::new("remote-folder", &["src/main.rs", "notes.txt"]);
    let root = std::fs::canonicalize(&folder.0).unwrap();
    let (workspace, cx) = open_new_window(cx);
    // Files that take their time and are not of this machine, as those of a connection.
    let elsewhere = |cx: &mut gpui::VisualTestContext| {
        let files: std::sync::Arc<dyn xm_project::Files> = std::sync::Arc::new(SlowFiles {
            executor: cx.executor(),
            writes: std::sync::Mutex::default(),
            elsewhere: true,
        });
        files
    };
    let open = |path: &std::path::Path, cx: &mut gpui::VisualTestContext| {
        let files = elsewhere(cx);
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_remote_folder(files, "ana@build", path, window, cx)
        })
    };
    let state = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, _| {
            let machine = workspace.machine().map(str::to_owned);
            (machine, workspace.files().is_local())
        })
    };

    // A folder that is not there: said when the files answer, and the window is as it was.
    let opened = open(&root.join("missing"), cx);
    pass_time(300, cx);
    assert!(at_once(opened).is_err());
    assert_eq!(state(cx), (None, true));

    // Until the files answer the window is still of this machine; then the folder is its
    // project, listed, with the machine in sight.
    let opened = open(&folder.0, cx);
    cx.run_until_parked();
    assert_eq!(state(cx), (None, true));
    pass_time(300, cx);
    assert!(at_once(opened).is_ok());
    assert_eq!(state(cx), (Some("ana@build".to_string()), false));
    let explorer = explorer_of(&workspace, cx);
    assert_eq!(explorer_rows(&explorer, cx), ["src/", "notes.txt"]);
    assert!(cx.debug_bounds("project-machine").is_some());
    let title = workspace.read_with(cx, |workspace, _| workspace.window_title());
    assert!(title.ends_with("\u{2014} ana@build"), "{title}");
    // Nothing of this machine was started for it, and nothing of it is remembered here.
    workspace.read_with(cx, |workspace, _| {
        assert!(workspace.file_index.is_none() && workspace.project_watch.is_none());
        assert!(workspace.settings_project.is_none());
    });

    // Its files are opened, edited and saved through those files.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_file(root.join("notes.txt"), window, cx);
    });
    pass_time(300, cx);
    assert_eq!(active_tab(&workspace, cx).0, "notes.txt");
    cx.simulate_input("x");
    cx.simulate_keystrokes("cmd-s");
    pass_time(600, cx);
    assert_eq!(
        std::fs::read_to_string(root.join("notes.txt")).unwrap(),
        "x"
    );
    assert!(!active_tab(&workspace, cx).1);

    // The terminal would be a shell of this machine: it says so and starts none.
    let built = std::rc::Rc::new(std::cell::RefCell::new(None));
    let panel = built.clone();
    cx.update(|_, cx| {
        let registry = cx.default_global::<BottomPanelRegistry>();
        let build = move |workspace, _: &mut Window, cx: &mut App| {
            let shell = (
                "/bin/sh".to_owned(),
                vec!["-c".to_owned(), "cat".to_owned()],
            );
            let view = cx.new(|cx| crate::TerminalPanel::new(workspace, shell, cx));
            *panel.borrow_mut() = Some(view.clone());
            view.into()
        };
        let registered = registry.register("terminal", "Terminal", xm_icons::Icon::Info, build);
        registered.unwrap();
        cx.refresh_windows();
    });
    cx.dispatch_action(crate::NewTerminal);
    cx.run_until_parked();
    let panel = built.borrow().clone().expect("the panel is built");
    // What it says is drawn with the next frame.
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    assert!(cx.debug_bounds("terminal-message").is_some());
    assert_eq!(panel.read_with(cx, |panel, _| panel.text()), "");

    // A folder of this machine, or another remote one, is not opened over it.
    let local = workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx)
    });
    assert!(local.unwrap_err().to_string().contains("ana@build"));
    assert!(at_once(open(&folder.0, cx)).is_err());

    // Close Folder gives the window back to this machine, with no tab of the other.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.close_folder(window, cx)
    });
    cx.run_until_parked();
    assert_eq!(state(cx), (None, true));
    let tabs = workspace.read_with(cx, |workspace, cx| workspace.area.pane.read(cx).tab_count());
    assert_eq!(tabs, 0);
}

#[gpui::test]
fn what_would_run_on_this_machine_says_so_in_a_window_on_another(cx: &mut TestAppContext) {
    let folder = TestFolder::new("remote-guards", &["src/main.rs", "notes.txt"]);
    let root = std::fs::canonicalize(&folder.0).unwrap();
    std::fs::write(root.join("src/main.rs"), "notes.txt\n").unwrap();
    let (workspace, cx) = open_new_window(cx);
    let files: std::sync::Arc<dyn xm_project::Files> = std::sync::Arc::new(SlowFiles {
        executor: cx.executor(),
        writes: std::sync::Mutex::default(),
        elsewhere: true,
    });
    let opened = workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_remote_folder(files, "ana@build", &root, window, cx)
    });
    pass_time(300, cx);
    assert!(at_once(opened).is_ok());
    let said = |cx: &mut gpui::VisualTestContext| told(cx).last().cloned().unwrap_or_default();

    // Go to File and a search in files: each says why not, and nothing is looked for on
    // this machine.
    cx.dispatch_action(GoToFile);
    assert!(said(cx).starts_with("Go to File is not available yet for a folder on ana@build"));
    assert!(workspace.read_with(cx, |workspace, _| workspace.file_finder.is_none()));
    cx.dispatch_action(FindInFiles);
    cx.simulate_input("notes");
    pass_time(1000, cx);
    let panel = search_panel(&workspace, cx);
    let (rows, notice) = panel.read_with(cx, |panel, cx| {
        (panel.rows_text(cx), panel.notice().map(str::to_owned))
    });
    assert_eq!(rows, [""; 0]);
    assert!(notice.is_some_and(|notice| {
        notice.starts_with("Find in Files is not available for a folder on ana@build")
    }));
    workspace.read_with(cx, |workspace, cx| {
        let matches = workspace.text_matches(root.clone(), "notes.txt".into(), "n".into(), cx);
        assert!(matches.is_none());
        assert!(workspace.not_here("Debugging").is_some());
    });

    // Go Back and Forward go between its files, without asking this disk for them.
    for name in ["notes.txt", "src/main.rs"] {
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_file(root.join(name), window, cx);
        });
        pass_time(300, cx);
    }
    assert_eq!(active_tab(&workspace, cx).0, "main.rs");
    cx.dispatch_action(GoBack);
    pass_time(300, cx);
    assert_eq!(active_tab(&workspace, cx).0, "notes.txt");

    // A rename is made by its files, and what names the file is not looked for here.
    let renamed = workspace.update_in(cx, |workspace, window, cx| {
        let project = workspace.project().unwrap();
        let named = |id: &&xm_project::EntryId| project.entry(**id).name() == "notes.txt";
        let entry = *project.children(project.root()).iter().find(named).unwrap();
        workspace.rename_entry(entry, "n2.txt", window, cx).is_ok()
    });
    pass_time(600, cx);
    assert!(renamed && root.join("n2.txt").exists() && !root.join("notes.txt").exists());
    assert!(workspace.read_with(cx, |workspace, _| workspace.edit_preview.is_none()));
}

#[gpui::test]
fn what_is_of_this_machine_opens_in_another_window_than_one_on_another(cx: &mut TestAppContext) {
    let folder = TestFolder::new("remote-local", &["notes.txt"]);
    let here = TestFolder::new("remote-local-here", &["mine.txt", "sub/deep.txt"]);
    let root = std::fs::canonicalize(&folder.0).unwrap();
    let (workspace, cx) = open_workspace(cx);
    let files: std::sync::Arc<dyn xm_project::Files> = std::sync::Arc::new(SlowFiles {
        executor: cx.executor(),
        writes: std::sync::Mutex::default(),
        elsewhere: true,
    });
    let opened = workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_remote_folder(files, "ana@build", &root, window, cx)
    });
    pass_time(300, cx);
    assert!(at_once(opened).is_ok());
    let (mine, sub) = (here.0.join("mine.txt"), here.0.join("sub"));
    let pane = workspace.read_with(cx, |workspace, _| workspace.area.pane.entity_id());
    let tabs = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, cx| workspace.area.pane.read(cx).tab_count())
    };
    let before = tabs(cx);

    // With no way to make a window, the user is told, and nothing opens here.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.drop_on_pane(pane, vec![mine.clone()], true, window, cx);
    });
    cx.run_until_parked();
    let said = told(cx);
    assert!(
        said.len() == 1 && said[0].contains("is on this machine"),
        "{said:?}"
    );
    assert_eq!(tabs(cx), before);

    // With one, each of these goes to it: a drop from outside, a recent folder, a file
    // of the user's own.
    let asked = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let taken = asked.clone();
    cx.update(|_, cx| {
        crate::LocalWindows::set(move |paths, _| taken.borrow_mut().push(paths), cx);
    });
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.drop_on_pane(pane, vec![mine.clone(), sub.clone()], true, window, cx);
        workspace.open_recent(&sub.clone().into(), window, cx);
        workspace.open_local_file(&mine, window, cx);
    });
    cx.run_until_parked();
    let expected = [
        vec![mine.clone(), sub.clone()],
        vec![sub.clone()],
        vec![mine.clone()],
    ];
    assert_eq!(*asked.borrow(), expected);
    assert_eq!(tabs(cx), before);
    assert_eq!(
        workspace.read_with(cx, |it, _| it.machine().map(str::to_owned)),
        Some("ana@build".into())
    );

    // A file of the project dragged to the pane is the other machine's, and opens here.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.drop_on_pane(pane, vec![root.join("notes.txt")], false, window, cx);
    });
    pass_time(300, cx);
    assert_eq!(active_tab(&workspace, cx).0, "notes.txt");
    assert_eq!(asked.borrow().len(), 3);

    // Save As would write where this machine's dialog says, on the other: not there.
    cx.dispatch_action(crate::SaveAs);
    cx.run_until_parked();
    let said = told(cx);
    assert!(
        said.last()
            .unwrap()
            .starts_with("Save As is not available yet"),
        "{said:?}"
    );
    assert!(!cx.did_prompt_for_new_path());
}

#[gpui::test]
fn open_remote_folder_connects_browses_and_opens(cx: &mut TestAppContext) {
    let Some(server) = xm_ssh::test_server::Server::start("open-remote") else {
        return;
    };
    std::fs::create_dir_all(server.folder.join("work/src")).unwrap();
    std::fs::write(server.folder.join("work/notes.txt"), "from there\n").unwrap();
    let (workspace, cx) = open_new_window(cx);
    cx.update(|_, cx| cx.set_global(crate::RemoteSsh(server.ssh())));
    let rows = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, cx| {
            let palette = workspace.command_palette.as_ref();
            let rows = palette.map(|(it, _)| it.read(cx).rows().map(ToString::to_string).collect());
            rows.unwrap_or_else(Vec::<String>::new)
        })
    };
    let shows = |row: String| move |cx: &mut gpui::VisualTestContext| rows(cx).contains(&row);

    // The hosts of the ssh configuration are offered; one that is typed is one more.
    cx.dispatch_action(crate::OpenRemoteFolder);
    assert_eq!(rows(cx), ["test", "locked", "silent"]);
    cx.simulate_input("ana@127.0.0.1");
    assert_eq!(rows(cx), ["Connect to ana@127.0.0.1"]);
    cx.simulate_keystrokes("cmd-a");
    cx.simulate_input("tes");
    assert_eq!(rows(cx)[0], "test");

    // Connected: the user's folder there is shown. A path typed goes to another, and
    // its folders are rows to go into.
    cx.simulate_keystrokes("enter");
    assert!(rows(cx)[0].starts_with("Connecting to test"));
    let at_home = |cx: &mut gpui::VisualTestContext| {
        rows(cx)
            .first()
            .is_some_and(|row| row.starts_with("Open /"))
    };
    wait_until(&workspace, "the folder there", cx, &at_home);
    cx.simulate_input(&server.folder.display().to_string());
    assert_eq!(rows(cx), [format!("Go to {}", server.folder.display())]);
    cx.simulate_keystrokes("enter");
    let there = format!("Open {}", server.folder.display());
    wait_until(&workspace, "the folder typed", cx, &shows(there));
    assert!(rows(cx).contains(&"work/".to_owned()) && rows(cx)[1] == "..");
    cx.simulate_input("work");
    cx.simulate_keystrokes("enter");
    let work = server.folder.join("work");
    wait_until(
        &workspace,
        "the folder inside",
        cx,
        &shows(format!("Open {}", work.display())),
    );

    // Opened: the window works on that machine, with its files.
    cx.simulate_keystrokes("enter");
    let opened = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, _| workspace.project().is_some())
    };
    wait_until(&workspace, "the project", cx, &opened);
    workspace.read_with(cx, |workspace, _| {
        assert_eq!(workspace.machine(), Some("test"));
        assert!(!workspace.files().is_local() && workspace.remote_connection.is_some());
    });
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_file(work.join("notes.txt"), window, cx);
    });
    let read = |cx: &mut gpui::VisualTestContext| active_tab(&workspace, cx).0 == "notes.txt";
    wait_until(&workspace, "the file", cx, &read);

    // A window that has a folder is told to make another; closing the folder ends the
    // connection.
    cx.dispatch_action(crate::OpenRemoteFolder);
    assert!(
        told(cx)
            .last()
            .unwrap()
            .starts_with("A remote folder opens in a window with no")
    );
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.leave_folder(window, cx)
    });
    assert!(workspace.read_with(cx, |workspace, _| workspace.remote_connection.is_none()));
}

#[gpui::test]
fn a_remote_folder_asked_for_in_a_window_with_a_folder_gets_a_new_window(cx: &mut TestAppContext) {
    let folder = TestFolder::new("remote-new-window", &["notes.txt"]);
    let (workspace, cx) = open_workspace(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&folder.0, window, cx).unwrap();
    });
    let made = std::rc::Rc::new(std::cell::RefCell::new(None));
    let kept = made.clone();
    cx.update(|_, cx| {
        let make = move |cx: &mut gpui::App| {
            let window = cx.open_window(gpui::WindowOptions::default(), |window, cx| {
                cx.new(|cx| Workspace::new(window, cx))
            });
            *kept.borrow_mut() = window.as_ref().ok().copied();
            window.ok()
        };
        crate::NewWindows::set(make, cx);
    });
    cx.dispatch_action(crate::OpenRemoteFolder);
    cx.run_until_parked();
    // This window is as it was; the new one asks for the machine.
    assert!(workspace.read_with(cx, |it, _| it.command_palette.is_none()));
    let new = made.borrow().expect("a window was made");
    let asks = new.update(cx, |it, _, _| {
        it.command_palette.is_some() && it.project().is_none()
    });
    assert!(asks.unwrap());
}

#[gpui::test]
fn a_slow_folder_of_another_machine_says_it_is_listed_and_can_be_given_up(cx: &mut TestAppContext) {
    let folder = TestFolder::new("remote-slow-list", &["src/main.rs"]);
    let root = std::fs::canonicalize(&folder.0).unwrap();
    let (workspace, cx) = open_new_window(cx);
    assert!(
        cx.debug_bounds("start-workspace.open_remote_folder")
            .is_some()
    );
    let files = |cx: &mut gpui::VisualTestContext| -> std::sync::Arc<dyn xm_project::Files> {
        std::sync::Arc::new(SlowFiles {
            executor: cx.executor(),
            writes: std::sync::Mutex::default(),
            elsewhere: true,
        })
    };
    let rows = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, cx| {
            let palette = workspace.command_palette.as_ref();
            let rows = palette.map(|(it, _)| it.read(cx).rows().map(ToString::to_string).collect());
            rows.unwrap_or_else(Vec::<String>::new)
        })
    };
    let browse = |cx: &mut gpui::VisualTestContext| {
        let files = files(cx);
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.browse_remote(files, "ana@build".into(), root.clone(), window, cx);
        });
    };
    let listing = format!(
        "Listing {} on ana@build... Enter or Escape gives up",
        root.display()
    );

    // Until the answer comes the window says what it waits for; then the folder shows.
    browse(cx);
    assert_eq!(rows(cx), std::slice::from_ref(&listing));
    pass_time(300, cx);
    assert_eq!(
        rows(cx),
        [
            format!("Open {}", root.display()),
            "..".into(),
            "src/".into()
        ]
    );
    cx.simulate_keystrokes("escape");

    // Given up while it waits: the answer that comes later shows nothing.
    browse(cx);
    assert_eq!(rows(cx), [listing]);
    cx.simulate_keystrokes("escape");
    pass_time(300, cx);
    assert_eq!(rows(cx), [""; 0]);
}

#[gpui::test]
fn a_lost_connection_keeps_the_tabs_and_reconnect_saves_them(cx: &mut TestAppContext) {
    use crate::remote_state::RemoteState;
    let Some(server) = xm_ssh::test_server::Server::start("lost") else {
        return;
    };
    let work = server.folder.join("work");
    std::fs::create_dir_all(&work).unwrap();
    std::fs::write(work.join("notes.txt"), "there\n").unwrap();
    std::fs::write(work.join("other.txt"), "other\n").unwrap();
    let connection = server.open("test").unwrap();
    let files = xm_ssh::SftpFiles::open(&connection).unwrap();
    let (workspace, cx) = open_new_window(cx);
    // An ssh that connects to nothing, for now: what is lost stays lost.
    let no_ssh = xm_ssh::Ssh {
        program: "/usr/bin/false".into(),
        ..server.ssh()
    };
    cx.update(|_, cx| cx.set_global(crate::RemoteSsh(no_ssh)));
    let opening = workspace.update_in(cx, |workspace, window, cx| {
        workspace.keep_remote(connection.clone(), window, cx);
        workspace.open_remote_folder(std::sync::Arc::new(files), "test", &work, window, cx)
    });
    let state =
        |cx: &mut gpui::VisualTestContext| workspace.read_with(cx, |it, _| it.remote_state());
    let status = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |it, _| it.remote_status().unwrap().to_string())
    };
    let has_project = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, _| workspace.project().is_some())
    };
    wait_until(&workspace, "the project", cx, &has_project);
    drop(opening);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_file(work.join("notes.txt"), window, cx);
    });
    let text = |cx: &mut gpui::VisualTestContext| {
        workspace.update(cx, |workspace, cx| {
            let view = workspace.area.pane.read(cx).active_view()?.entity_id();
            Some(workspace.view_document(view, cx)?.read(cx).buffer().text())
        })
    };
    wait_until(&workspace, "the file", cx, &|cx| {
        text(cx).as_deref() == Some("there\n")
    });
    cx.simulate_input("edited ");
    assert_eq!(active_tab(&workspace, cx), ("notes.txt".into(), true));
    assert_eq!(status(cx), "SSH: test");
    assert!(cx.debug_bounds("remote-status").is_some());

    // The connection ends under the window. A save asked before that is noticed says
    // what SFTP does, and a file opened then has a tab that says it was not read.
    let explorer = explorer_of(&workspace, cx);
    assert_eq!(explorer_rows(&explorer, cx), ["notes.txt", "other.txt"]);
    connection.close();
    workspace.update(cx, |workspace, cx| workspace.refresh_project(cx));
    cx.dispatch_action(Save);
    wait_until(&workspace, "the save that fails", cx, &|cx| {
        cx.has_pending_prompt()
    });
    assert_eq!(cx.pending_prompt().unwrap().0, "Could not save notes.txt");
    cx.simulate_prompt_answer("Ok");
    let open = |name: &str, cx: &mut gpui::VisualTestContext| {
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_file(work.join(name), window, cx);
        });
    };
    open("other.txt", cx);
    wait_until(&workspace, "the tab", cx, &|cx| {
        active_tab(&workspace, cx).0 == "other.txt"
    });
    // Noticed at the next check and said once; it tries again by itself, in vain.
    pass_time(6000, cx);
    wait_until(&workspace, "the loss", cx, &|cx| {
        state(cx) == RemoteState::NotConnected && !told(cx).is_empty()
    });
    assert!(told(cx)[0].starts_with("The connection to test was lost."));
    pass_time(5000, cx);
    wait_until(&workspace, "a second try", cx, &|cx| {
        state(cx) == RemoteState::NotConnected
    });
    assert_eq!(told(cx).len(), 1);
    assert_eq!(status(cx), "SSH: test (not connected)");
    assert_eq!(text(cx), None);
    // The Explorer has the tree it had, also asked again before and after the loss was
    // known; what is done in it says that the machine is not connected.
    assert_eq!(explorer_rows(&explorer, cx), ["notes.txt", "other.txt"]);
    workspace.update(cx, |workspace, cx| workspace.refresh_project(cx));
    assert_eq!(explorer_rows(&explorer, cx), ["notes.txt", "other.txt"]);
    let refused = workspace.update_in(cx, |workspace, window, cx| {
        let project = workspace.project().unwrap();
        let (root, file) = (project.root(), project.children(project.root())[0]);
        let renamed = workspace.rename_entry(file, "new.txt", window, cx);
        let created = workspace.create_entry(root, "more.txt", false, window, cx);
        let created = futures::FutureExt::now_or_never(created).flatten();
        [renamed.err(), created.and_then(Result::err)].map(|it| it.unwrap().to_string())
    });
    for why in refused {
        assert!(why.starts_with("test is not connected."), "{why}");
    }
    assert!(!work.join("new.txt").exists() && !work.join("more.txt").exists());
    // The other tab is there with what was typed; saving says why it cannot, at once.
    open("notes.txt", cx);
    assert_eq!(active_tab(&workspace, cx), ("notes.txt".into(), true));
    cx.dispatch_action(Save);
    let (_, why) = cx.pending_prompt().expect("a save that cannot be is said");
    assert!(why.starts_with("test is not connected. Reconnect"), "{why}");
    cx.simulate_prompt_answer("Ok");
    assert_eq!(
        std::fs::read_to_string(work.join("notes.txt")).unwrap(),
        "there\n"
    );

    // The machine can be reached again: the next try connects, nothing is asked, the
    // file that was not read is, and the save is made.
    cx.update(|_, cx| cx.set_global(crate::RemoteSsh(server.ssh())));
    pass_time(10000, cx);
    wait_until(&workspace, "the connection", cx, &|cx| {
        state(cx) == RemoteState::Connected
    });
    assert_eq!(status(cx), "SSH: test");
    open("other.txt", cx);
    wait_until(&workspace, "the file read", cx, &|cx| {
        text(cx).as_deref() == Some("other\n")
    });
    open("notes.txt", cx);
    cx.dispatch_action(Save);
    let saved = |_: &mut gpui::VisualTestContext| {
        std::fs::read_to_string(work.join("notes.txt")).unwrap() == "edited there\n"
    };
    wait_until(&workspace, "the save", cx, &saved);
    assert_eq!(told(cx).len(), 1);
    // Reconnect, asked for, makes another connection.
    cx.dispatch_action(crate::ReconnectRemote);
    assert_eq!(status(cx), "SSH: test (connecting...)");
    wait_until(&workspace, "the connection", cx, &|cx| {
        state(cx) == RemoteState::Connected
    });

    // Disconnect is the user's: nothing is said, and a file cannot be read meanwhile.
    workspace.update(cx, |workspace, cx| workspace.disconnect_remote(cx));
    assert_eq!(status(cx), "SSH: test (not connected)");
    pass_time(60000, cx);
    assert_eq!(told(cx).len(), 1);
    assert_eq!(status(cx), "SSH: test (not connected)");
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.leave_folder(window, cx)
    });
    assert!(workspace.read_with(cx, |it, _| it.remote_status().is_none()));
}

#[gpui::test]
fn the_language_servers_of_another_machine_open_definitions_hear_of_files_and_come_back(
    cx: &mut TestAppContext,
) {
    use crate::remote_state::RemoteState;
    let Some(server) = xm_ssh::test_server::Server::start("lsp-work") else {
        return;
    };
    // The fake server's definition is in the `b.card` of a path where every `a.card` is
    // `b.card`: with a folder named so, that is a file outside the folder of the window.
    let work = server.folder.join("in-a.card");
    let outside = server.folder.join("in-b.card/app");
    std::fs::create_dir_all(work.join("app")).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(work.join("app/cards.toml"), "").unwrap();
    std::fs::write(work.join("app/a.card"), "one\ntwo\n").unwrap();
    std::fs::write(outside.join("b.card"), "one more\nline two\n").unwrap();
    let log = std::env::temp_dir().join(format!("xmide-there-log-{}", std::process::id()));
    let _ = std::fs::remove_file(&log);
    let connection = server.open("test").unwrap();
    let files = xm_ssh::SftpFiles::open(&connection).unwrap();
    let (workspace, cx) = open_new_window(cx);
    let args = ["--watch".to_owned(), format!("--log={}", log.display())];
    cx.update(|_, cx| {
        declare_card_server(&args, cx);
        cx.set_global(crate::RemoteSsh(server.ssh()));
    });
    let opening = workspace.update_in(cx, |workspace, window, cx| {
        workspace.keep_remote(connection.clone(), window, cx);
        workspace.open_remote_folder(std::sync::Arc::new(files), "test", &work, window, cx)
    });
    let has_project = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, _| workspace.project().is_some())
    };
    wait_until(&workspace, "the project", cx, &has_project);
    drop(opening);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_file(work.join("app/a.card"), window, cx);
    });
    // The process here of the server that was told of the document.
    let process = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, _| {
            let told = |running: &&crate::language_servers::Running| !running.documents.is_empty();
            let running = workspace.language_servers.iter().find(told)?;
            running
                .watches()
                .then_some(running.server.as_ref()?.process_id())
        })
    };
    expect_project_roots(&workspace, &[("app", "cards/deck")], cx);
    wait_until(&workspace, "the server", cx, &|cx| process(cx).is_some());
    let first = process(cx).unwrap();

    // A definition in a file outside the folder: read from the other machine, in a tab
    // of its own, with the cursor where the server said.
    cx.simulate_keystrokes("cmd-up f12");
    wait_until(&workspace, "the definition", cx, &|cx| {
        workspace.read_with(cx, |workspace, cx| {
            let pane = workspace.area.pane.read(cx);
            let editor = pane.active_view().cloned();
            editor.is_some_and(|it| it.downcast::<Editor>().is_ok())
                && pane.active_title().is_some_and(|it| it == "b.card")
        })
    });
    assert_eq!(active_selection(&workspace, cx), ("b.card".into(), 12..12));
    // It is in no project of the window: no server is told of it, and this machine's
    // disk is not asked where it really is.
    workspace.read_with(cx, |workspace, cx| {
        let outside = workspace
            .open_files
            .iter()
            .find(|it| it.path.ends_with("b.card"));
        assert!(workspace.routed_file(outside.unwrap(), cx).is_none());
    });

    // A file made on the other machine: the next list of its files has it, and the
    // server, which asked to hear of cards, is told.
    let heard = |name: &str, kind: u64| {
        let log = std::fs::read_to_string(&log).unwrap_or_default();
        let lines = log
            .lines()
            .filter(|it| it.contains("didChangeWatchedFiles"));
        let lines = lines.filter_map(|it| serde_json::from_str::<serde_json::Value>(it).ok());
        let changes = lines.flat_map(|it| it["params"]["changes"].as_array().cloned().unwrap());
        let is_it = |it: &serde_json::Value| {
            it["uri"].as_str().unwrap().ends_with(name) && it["type"].as_u64() == Some(kind)
        };
        changes.filter(is_it).count()
    };
    std::fs::write(work.join("app/new.card"), "new\n").unwrap();
    workspace.update(cx, |workspace, cx| workspace.list_remote_files(cx));
    wait_until(&workspace, "the new file to be told", cx, &|_| {
        heard("new.card", 1) == 1
    });
    std::fs::remove_file(work.join("app/new.card")).unwrap();
    workspace.update(cx, |workspace, cx| workspace.list_remote_files(cx));
    wait_until(&workspace, "the file that went to be told", cx, &|_| {
        heard("new.card", 3) == 1
    });

    // The connection goes, and the servers with it: said once, for the connection.
    // When it is made again they are started again, and told of the document.
    connection.close();
    let state =
        |cx: &mut gpui::VisualTestContext| workspace.read_with(cx, |it, _| it.remote_state());
    pass_time(10000, cx);
    wait_until(&workspace, "the connection again", cx, &|cx| {
        pass_time(1000, cx);
        state(cx) == RemoteState::Connected && process(cx).is_some_and(|it| it != first)
    });
    let said = told(cx);
    assert!(
        said.iter().all(|it| !it.contains("language server")),
        "{said:?}"
    );
    assert!(said.len() <= 1, "{said:?}");
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.leave_folder(window, cx)
    });
    let _ = std::fs::remove_file(&log);
}

#[gpui::test]
fn the_users_run_configurations_of_a_folder_of_another_machine_are_read_and_edited_there(
    cx: &mut TestAppContext,
) {
    use crate::user_run_configurations::{USER_RUN_EXAMPLE, USER_RUN_FILE, USER_RUN_OWNER};
    let Some(server) = xm_ssh::test_server::Server::start("run-file") else {
        return;
    };
    let work = server.folder.join("work");
    std::fs::create_dir_all(&work).unwrap();
    std::fs::write(work.join("a.txt"), "").unwrap();
    let file = work.join(USER_RUN_FILE);
    let connection = server.open("test").unwrap();
    let files = xm_ssh::SftpFiles::open(&connection).unwrap();
    let (workspace, cx) = open_new_window(cx);
    let opening = workspace.update_in(cx, |workspace, window, cx| {
        workspace.keep_remote(connection.clone(), window, cx);
        workspace.open_remote_folder(std::sync::Arc::new(files), "test", &work, window, cx)
    });
    let has_project = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, _| workspace.project().is_some())
    };
    wait_until(&workspace, "the project", cx, &has_project);
    drop(opening);
    // The labels of what the user's file of the folder says can be run.
    let listed = |cx: &mut gpui::VisualTestContext| {
        workspace.update(cx, |workspace, cx| workspace.sync_run_roots(cx));
        cx.run_until_parked();
        cx.update(|_, cx| {
            let all = cx.default_global::<RunConfigurations>();
            let runs = all.of(USER_RUN_OWNER, &work).unwrap_or_default();
            runs.iter().map(|it| it.label.clone()).collect::<Vec<_>>()
        })
    };
    assert_eq!(listed(cx), [""; 0]);

    // Edit writes the example there, and shows the file read from there.
    cx.dispatch_action(crate::EditRunConfigurations);
    let text = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, cx| {
            let view = workspace.area.pane.read(cx).active_view()?.clone();
            let editor = view.downcast::<Editor>().ok()?;
            Some(editor.read(cx).buffer().text())
        })
    };
    wait_until(&workspace, "the file", cx, &|cx| text(cx).is_some());
    assert_eq!(text(cx).as_deref(), Some(USER_RUN_EXAMPLE));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), USER_RUN_EXAMPLE);

    // Add puts an entry at its end, in the editor; saved, it is listed.
    workspace.update_in(cx, |workspace, window, cx| {
        let templates = crate::run_templates::run_templates(&[]);
        workspace.add_run_template(&templates[0], window, cx);
    });
    wait_until(&workspace, "the entry", cx, &|cx| {
        text(cx).is_some_and(|text| text.len() > USER_RUN_EXAMPLE.len())
    });
    cx.dispatch_action(Save);
    wait_until(&workspace, "the configuration", cx, &|cx| {
        listed(cx) == ["New Configuration"]
    });

    // Written there by someone else: what is listed follows when it is read again.
    let other = "[[run]]\nname = \"Theirs\"\nprogram = \"ls\"\n";
    std::fs::write(&file, other).unwrap();
    workspace.update(cx, |workspace, cx| workspace.refresh_run_configurations(cx));
    wait_until(&workspace, "their configuration", cx, &|cx| {
        listed(cx) == ["Theirs"]
    });
    assert_eq!(told(cx), [""; 0]);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.leave_folder(window, cx)
    });
}

#[gpui::test]
fn an_editor_that_keeps_the_data_opens_the_files_of_the_folder_of_another_machine(
    cx: &mut TestAppContext,
) {
    let Some(server) = xm_ssh::test_server::Server::start("data-editor") else {
        return;
    };
    let work = server.folder.join("work");
    std::fs::create_dir_all(&work).unwrap();
    std::fs::write(work.join("a.card"), "inside\n").unwrap();
    std::fs::write(server.folder.join("out.card"), "outside\n").unwrap();
    let connection = server.open("test").unwrap();
    let files = xm_ssh::SftpFiles::open(&connection).unwrap();
    let (workspace, cx) = open_new_window(cx);
    register_card_editor("cards", true, "card", cx);
    let opening = workspace.update_in(cx, |workspace, window, cx| {
        workspace.keep_remote(connection.clone(), window, cx);
        workspace.open_remote_folder(std::sync::Arc::new(files), "test", &work, window, cx)
    });
    let has_project = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, _| workspace.project().is_some())
    };
    wait_until(&workspace, "the project", cx, &has_project);
    drop(opening);
    // In the folder, whose machine is how the editor reaches the file: its own editor.
    // Outside it nothing says where the file is to whoever reads it: as text.
    let opens_in = |path: std::path::PathBuf, cx: &mut gpui::VisualTestContext| {
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_file(&path, window, cx);
            let file = workspace.open_files.iter().find(|it| it.path == path);
            file.unwrap()
                .custom_editor
                .as_ref()
                .map(|it| it.0.to_string())
        })
    };
    assert_eq!(opens_in(work.join("a.card"), cx).as_deref(), Some("cards"));
    assert_eq!(opens_in(server.folder.join("out.card"), cx), None);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.leave_folder(window, cx)
    });
}

/// A language server that `sh` runs, for a container where nothing else is: it answers
/// `initialize`, and for each document it is told of it says that something is wrong in
/// its first three characters, with the name of the machine it runs on.
const SHELL_LANGUAGE_SERVER: &str = r#"send() { printf 'Content-Length: %s\r\n\r\n%s' "${#1}" "$1"; }
while :; do
  len=
  while IFS= read -r line; do
    line=$(printf '%s' "$line" | tr -d '\r')
    [ -z "$line" ] && break
    case $line in Content-Length:*) len=${line#Content-Length: } ;; esac
  done
  [ -n "$len" ] || exit 0
  body=$(dd bs=1 count="$len" 2>/dev/null)
  id=$(printf '%s' "$body" | sed -n 's/^[^i]*"id":\([0-9]*\).*/\1/p')
  case $body in
    *'"method":"initialize",'*)
      send "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"capabilities\":{\"textDocumentSync\":1}}}" ;;
    *'"method":"textDocument/didOpen"'*)
      uri=$(printf '%s' "$body" | sed -n 's/.*"uri":"\([^"]*\)".*/\1/p')
      at='{"start":{"line":0,"character":0},"end":{"line":0,"character":3}}'
      wrong="{\"range\":$at,\"severity\":1,\"message\":\"seen on $(hostname)\"}"
      send "{\"jsonrpc\":\"2.0\",\"method\":\"textDocument/publishDiagnostics\",\"params\":{\"uri\":\"$uri\",\"diagnostics\":[$wrong]}}" ;;
    *'"method":"shutdown"'*) send "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":null}" ;;
    *'"method":"exit"'*) exit 0 ;;
  esac
done
"#;

#[gpui::test]
fn containers_are_reached_with_the_command_the_settings_name(cx: &mut TestAppContext) {
    let folder = TestFolder::new("container-command", &["settings.toml"]);
    let settings = folder.0.join("settings.toml");
    std::fs::write(
        &settings,
        "containers.command = ' xmide-no-such-command '\n",
    )
    .unwrap();
    cx.update(|cx| {
        let mut registry = xm_settings::SettingsRegistry::default();
        crate::register_container_settings(&mut registry).unwrap();
        // With no settings yet, it is docker.
        assert_eq!(
            crate::remote_container::container_command(cx).program,
            std::path::Path::new("docker")
        );
        init_settings(registry, Some(settings.clone()), cx);
    });
    let (workspace, cx) = open_workspace(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.choose_container(window, cx);
    });
    wait_until(&workspace, "what is said of the command", cx, &|cx| {
        !told(cx).is_empty()
    });
    let said = told(cx);
    let why = "The containers were not listed: xmide-no-such-command could not be run: ";
    assert!(said[0].starts_with(why), "{said:?}");
}

#[gpui::test]
fn a_language_server_runs_in_a_container_and_one_without_the_commands_is_refused(
    cx: &mut TestAppContext,
) {
    use xm_container::test_container::Running;
    let Some(container) = Running::start("lsp") else {
        return;
    };
    let script = std::env::temp_dir().join(format!("xmide-shell-ls-{}", std::process::id()));
    std::fs::write(&script, SHELL_LANGUAGE_SERVER).unwrap();
    container.run(&["mkdir", "-p", "/work/app", "/srv"]);
    container.run(&["touch", "/work/app/cards.toml"]);
    container.run(&["sh", "-c", "printf 'one\\ntwo\\n' > /work/app/a.card"]);
    let copied = std::process::Command::new(xm_container::test_container::program())
        .arg("cp")
        .arg(&script)
        .arg(format!("{}:/srv/ls.sh", container.0))
        .output();
    let _ = std::fs::remove_file(&script);
    assert!(copied.is_ok_and(|it| it.status.success()));
    // The window reaches containers with the command of the tests, as the settings say.
    let settings = TestFolder::new("container-lsp", &["settings.toml"]);
    let settings = settings.0.join("settings.toml");
    let command = xm_container::test_container::program();
    std::fs::write(&settings, format!("containers.command = '{command}'\n")).unwrap();
    cx.update(|cx| {
        let mut registry = xm_settings::SettingsRegistry::default();
        crate::register_container_settings(&mut registry).unwrap();
        init_settings(registry, Some(settings.clone()), cx);
    });
    let work = PathBuf::from("/work");
    let docker = xm_container::test_container::command();
    let connected = crate::remote_open::connect_container(docker.clone(), container.0.clone());
    let (remote, files, _) = connected.recv_blocking().unwrap().unwrap();

    let (workspace, cx) = open_new_window(cx);
    cx.update(|_, cx| {
        let kinds = cx.default_global::<ProjectKindRegistry>();
        let marks = |name: &str| name == "cards.toml";
        kinds.register("cards", "deck", marks).unwrap();
        let languages = cx.default_global::<LanguageIdRegistry>();
        languages.register("cards", "card", |name| name.ends_with(".card").then_some(5));
        let server = DeclaredLanguageServer {
            owner: "cards".into(),
            owner_name: "Cards".into(),
            id: "shell-ls".into(),
            languages: vec!["card".into()],
            projects: vec!["deck".into()],
            program: "sh".into(),
            args: vec!["/srv/ls.sh".into()],
            settings: None,
        };
        cx.default_global::<LanguageServerRegistry>()
            .register(server);
    });
    let opening = workspace.update_in(cx, |workspace, window, cx| {
        workspace.keep_remote(remote, window, cx);
        workspace.open_remote_folder(files, "box", &work, window, cx)
    });
    let has_project = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, _| workspace.project().is_some())
    };
    wait_until(&workspace, "the project", cx, &has_project);
    drop(opening);
    let file = work.join("app/a.card");
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_file(&file, window, cx);
    });
    expect_project_roots(&workspace, &[("app", "cards/deck")], cx);
    // What the server, in the container, found in the file of the container.
    let found = |cx: &mut gpui::VisualTestContext| {
        workspace.update(cx, |workspace, _| {
            let found = workspace.diagnostics_of(&file);
            found
                .into_iter()
                .map(|it| (it.range, it.problem.message))
                .collect::<Vec<_>>()
        })
    };
    wait_until(&workspace, "what the server says", cx, &|cx| {
        !found(cx).is_empty()
    });
    let machine = container.run(&["hostname"]);
    assert_eq!(found(cx), [(0..3, format!("seen on {}", machine.trim()))]);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.leave_folder(window, cx)
    });
    cx.run_until_parked();

    // Without one of the commands its files take, and then without a shell: refused,
    // saying which.
    let refused = |cx: &mut gpui::VisualTestContext| {
        let before = told(cx).len();
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.connect_container(&container.0, "box", None, window, cx);
        });
        wait_until(&workspace, "the refusal", cx, &|cx| told(cx).len() > before);
        told(cx).last().cloned().unwrap()
    };
    container.run(&["rm", "/usr/bin/wc", "/bin/stat"]);
    assert_eq!(
        refused(cx),
        "box was not opened: the container does not have: wc, stat"
    );
    container.run(&["rm", "/bin/sh"]);
    assert_eq!(
        refused(cx),
        "box was not opened: the container does not have: sh"
    );
}

#[gpui::test]
fn a_machine_that_stops_answering_is_noticed_and_connected_to_again(cx: &mut TestAppContext) {
    use crate::remote_state::RemoteState;
    let Some(server) = xm_ssh::test_server::Server::start("silent") else {
        return;
    };
    let work = server.folder.join("work");
    std::fs::create_dir_all(&work).unwrap();
    // The window's connection stays; its files go through another, which ends: ssh says
    // that it is there, and the other machine does not answer.
    let (connection, other) = (server.open("test").unwrap(), server.open("test").unwrap());
    let files = xm_ssh::SftpFiles::open(&other).unwrap();
    let (workspace, cx) = open_new_window(cx);
    cx.update(|_, cx| cx.set_global(crate::RemoteSsh(server.ssh())));
    let opening = workspace.update_in(cx, |workspace, window, cx| {
        workspace.keep_remote(connection.clone(), window, cx);
        workspace.open_remote_folder(std::sync::Arc::new(files), "test", &work, window, cx)
    });
    let has_project = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, _| workspace.project().is_some())
    };
    wait_until(&workspace, "the project", cx, &has_project);
    drop(opening);
    other.close();

    // The checks that only ask ssh see nothing; the one that asks the machine does.
    for _ in 0..3 {
        pass_time(5000, cx);
    }
    assert!(told(cx).is_empty() && connection.is_open());
    pass_time(5000, cx);
    wait_until(&workspace, "the loss", cx, &|cx| !told(cx).is_empty());
    assert!(told(cx)[0].starts_with("The connection to test was lost."));
    // Connected to again by itself: the files answer, through a new connection.
    let connected = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |it, _| it.remote_state()) == RemoteState::Connected
    };
    wait_until(&workspace, "the connection", cx, &connected);
    assert!(!connection.is_open());
    let files = workspace.read_with(cx, |workspace, _| workspace.files());
    let listed = futures::executor::block_on(files.folder(&work));
    assert!(listed.is_ok() && told(cx).len() == 1);
}

#[gpui::test]
fn a_place_asked_for_in_a_file_that_is_being_read_is_gone_to_once_it_is_shown(
    cx: &mut TestAppContext,
) {
    let folder = TestFolder::new("place-while-reading", &["a.txt", "b.txt"]);
    let root = std::fs::canonicalize(&folder.0).unwrap();
    std::fs::write(root.join("a.txt"), "one\ntwo\nthree\nfour\n").unwrap();
    std::fs::write(root.join("b.txt"), "one\ntwo\n").unwrap();
    let (workspace, cx) = open_workspace(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&root, window, cx).unwrap();
    });
    use_slow_files(&workspace, &[], cx);
    let show = |name: &str, line: usize, cx: &mut gpui::VisualTestContext| {
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.show_line(&root.join(name), line, window, cx)
        })
    };
    let position = |cx: &mut gpui::VisualTestContext| {
        let position = workspace.read_with(cx, |workspace, cx| workspace.position_status(cx));
        position.map(|position| position.to_string())
    };
    let waiting = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, _| workspace.wanted_in_editor.len())
    };

    // Asked twice while the tab says that the file is being opened: the last one is
    // where the cursor is once the file is shown.
    assert!(!show("a.txt", 1, cx));
    assert!(!show("a.txt", 3, cx));
    assert_eq!((position(cx), waiting(cx)), (None, 1));
    pass_time(300, cx);
    assert_eq!(active_tab(&workspace, cx).0, "a.txt");
    assert_eq!((position(cx).as_deref(), waiting(cx)), (Some("4:1"), 0));
    // Shown already: at once, as with the files of this machine.
    assert!(show("a.txt", 2, cx));
    assert_eq!(position(cx).as_deref(), Some("3:1"));

    // Its tab closed before the file is read: nothing happens.
    assert!(!show("b.txt", 1, cx));
    assert_eq!(waiting(cx), 1);
    cx.dispatch_action(CloseActiveTab);
    pass_time(300, cx);
    assert_eq!(
        (active_tab(&workspace, cx).0.as_str(), waiting(cx)),
        ("a.txt", 0)
    );
    assert_eq!(position(cx).as_deref(), Some("3:1"));

    // Go Back goes to a place in a file that has to be read again.
    assert!(!show("b.txt", 1, cx));
    pass_time(300, cx);
    assert_eq!(position(cx).as_deref(), Some("2:1"));
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_file(root.join("a.txt"), window, cx);
    });
    cx.dispatch_action(CloseActiveTab);
    pass_time(300, cx);
    assert_eq!(active_tab(&workspace, cx).0, "b.txt");
    cx.dispatch_action(GoBack);
    // The files are asked first whether it is still there: nothing moves until they say.
    assert_eq!(active_tab(&workspace, cx).0, "b.txt");
    pass_time(600, cx);
    assert_eq!(active_tab(&workspace, cx).0, "a.txt");
    assert_eq!(position(cx).as_deref(), Some("3:1"));
}

#[gpui::test]
fn go_back_passes_over_a_file_that_is_gone_where_the_files_take_time(cx: &mut TestAppContext) {
    let folder = TestFolder::new("places-slow", &["a.txt", "b.txt", "c.txt", "d.txt"]);
    let root = std::fs::canonicalize(&folder.0).unwrap();
    for name in ["a.txt", "b.txt", "c.txt", "d.txt"] {
        std::fs::write(root.join(name), "one\ntwo\nthree\n").unwrap();
    }
    let (workspace, cx) = open_workspace(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&root, window, cx).unwrap();
    });
    use_slow_files(&workspace, &[], cx);
    let position = |cx: &mut gpui::VisualTestContext| {
        let position = workspace.read_with(cx, |workspace, cx| workspace.position_status(cx));
        position.map(|position| position.to_string())
    };
    // A place in each file, in turn; then the tabs of the two in the middle are closed.
    for (name, line) in [("a.txt", 1), ("b.txt", 2), ("c.txt", 1), ("d.txt", 2)] {
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.show_line(&root.join(name), line, window, cx)
        });
        pass_time(300, cx);
        assert_eq!(active_tab(&workspace, cx).0, name);
    }
    for name in ["b.txt", "c.txt"] {
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_file(root.join(name), window, cx);
        });
        cx.dispatch_action(CloseActiveTab);
        pass_time(300, cx);
    }
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_file(root.join("d.txt"), window, cx);
    });
    pass_time(300, cx);
    assert_eq!(position(cx).as_deref(), Some("3:1"));

    // The two before are deleted by another program: Go Back asks the files, which take
    // their time, and passes over both.
    std::fs::remove_file(root.join("b.txt")).unwrap();
    std::fs::remove_file(root.join("c.txt")).unwrap();
    cx.dispatch_action(GoBack);
    assert_eq!(active_tab(&workspace, cx).0, "d.txt");
    pass_time(600, cx);
    assert_eq!(active_tab(&workspace, cx).0, "a.txt");
    assert_eq!(position(cx).as_deref(), Some("2:1"));
    assert_eq!(
        tabs_and_message(&workspace, cx).0,
        ["Untitled-1", "a.txt", "d.txt"]
    );
    // And forward again, to where it came from.
    cx.dispatch_action(GoForward);
    pass_time(300, cx);
    assert_eq!(active_tab(&workspace, cx).0, "d.txt");
    assert_eq!(position(cx).as_deref(), Some("3:1"));
}

#[gpui::test]
fn a_place_in_a_file_open_under_another_spelling_is_gone_to_in_its_tab(cx: &mut TestAppContext) {
    let folder = TestFolder::new("place-other-spelling", &["a.txt", "sub/b.txt"]);
    let root = std::fs::canonicalize(&folder.0).unwrap();
    std::fs::write(root.join("a.txt"), "one\ntwo\nthree\nfour\n").unwrap();
    std::os::unix::fs::symlink(root.join("a.txt"), root.join("sub/link.txt")).unwrap();
    let (workspace, cx) = open_workspace(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&root, window, cx).unwrap();
    });
    use_slow_files(&workspace, &[], cx);
    let show = |path: &str, line: usize, cx: &mut gpui::VisualTestContext| {
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.show_line(&root.join(path), line, window, cx)
        })
    };
    let position = |cx: &mut gpui::VisualTestContext| {
        let position = workspace.read_with(cx, |workspace, cx| workspace.position_status(cx));
        position.map(|position| position.to_string())
    };
    show("a.txt", 0, cx);
    pass_time(300, cx);
    assert_eq!(position(cx).as_deref(), Some("1:1"));

    // The same file by a link: its tab is joined with the first when the files say so,
    // and the place asked for is gone to there. Through `..` it is the same.
    for (path, line, at) in [("sub/link.txt", 2, "3:1"), ("sub/../a.txt", 3, "4:1")] {
        assert!(!show(path, line, cx));
        pass_time(300, cx);
        assert_eq!(tabs_and_message(&workspace, cx).0, ["Untitled-1", "a.txt"]);
        assert_eq!(position(cx).as_deref(), Some(at));
    }
}

#[gpui::test]
fn what_changes_on_the_other_machine_is_seen_while_the_window_is_in_front(cx: &mut TestAppContext) {
    let folder = TestFolder::new("remote-changes", &["src/main.rs", "notes.txt"]);
    let root = std::fs::canonicalize(&folder.0).unwrap();
    std::fs::write(root.join("notes.txt"), "one\n").unwrap();
    let (workspace, cx) = open_new_window(cx);
    let files: std::sync::Arc<dyn xm_project::Files> = std::sync::Arc::new(SlowFiles {
        executor: cx.executor(),
        writes: std::sync::Mutex::default(),
        elsewhere: true,
    });
    let opened = workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_remote_folder(files, "ana@build", &root, window, cx)
    });
    pass_time(300, cx);
    assert!(at_once(opened).is_ok());
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_file(root.join("notes.txt"), window, cx);
    });
    pass_time(300, cx);
    let explorer = explorer_of(&workspace, cx);
    // A window of the tests is not in front until it is put there.
    cx.update(|window, _| window.activate_window());
    pass_time(300, cx);
    let text = |cx: &mut gpui::VisualTestContext| {
        workspace.update(cx, |workspace, cx| {
            let view = workspace.area.pane.read(cx).active_view()?.entity_id();
            Some(workspace.view_document(view, cx)?.read(cx).buffer().text())
        })
    };
    assert_eq!(explorer_rows(&explorer, cx), ["src/", "notes.txt"]);

    // Another program there makes a file and changes the open one: not seen at once,
    // and seen at the next look.
    std::fs::write(root.join("made.txt"), "").unwrap();
    std::fs::write(root.join("notes.txt"), "one\ntwo, from there\n").unwrap();
    pass_time(5000, cx);
    assert_eq!(explorer_rows(&explorer, cx), ["src/", "notes.txt"]);
    pass_time(5500, cx);
    assert_eq!(
        explorer_rows(&explorer, cx),
        ["src/", "made.txt", "notes.txt"]
    );
    assert_eq!(text(cx).as_deref(), Some("one\ntwo, from there\n"));

    // In the background nothing is asked; back in front, it looks at once.
    cx.deactivate_window();
    std::fs::remove_file(root.join("made.txt")).unwrap();
    pass_time(30000, cx);
    assert_eq!(
        explorer_rows(&explorer, cx),
        ["src/", "made.txt", "notes.txt"]
    );
    cx.update(|window, _| window.activate_window());
    pass_time(300, cx);
    assert_eq!(explorer_rows(&explorer, cx), ["src/", "notes.txt"]);

    // Left: nothing looks any more.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.leave_folder(window, cx)
    });
    assert!(workspace.read_with(cx, |workspace, _| workspace.remote_look.is_none()));
}

#[gpui::test]
fn go_to_file_lists_the_files_of_a_folder_of_another_machine(cx: &mut TestAppContext) {
    use crate::remote_index::list_files_there;
    let Some(server) = xm_ssh::test_server::Server::start("list") else {
        return;
    };
    let make = |folder: &std::path::Path, files: &[&str]| {
        for file in files {
            let path = folder.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "").unwrap();
        }
    };
    let connection = server.open("test").unwrap();

    // With no repository, every file; a name that would be a command in a shell is a
    // name.
    let plain = server.folder.join("pl'ain $(touch made) -x");
    make(&plain, &["b.txt", "in/a b.txt", "in/-n"]);
    let listed = list_files_there(&connection.clone().into(), &plain, false).unwrap();
    assert_eq!(listed, ["b.txt", "in/-n", "in/a b.txt"]);
    assert!(!plain.join("made").exists() && !server.folder.join("made").exists());
    let gone = list_files_there(
        &connection.clone().into(),
        &server.folder.join("none"),
        false,
    );
    assert!(gone.is_err());

    // In a repository, not what git ignores; a file that is not added yet is listed.
    let work = server.folder.join("work");
    make(&work, &["src/main.rs", "notes.txt", "target/out.rs"]);
    std::fs::write(work.join(".gitignore"), "target/\n").unwrap();
    let git = std::process::Command::new("git")
        .arg("init")
        .arg("-q")
        .arg(&work)
        .status();
    if !git.is_ok_and(|status| status.success()) {
        eprintln!("xm_workspace: the rest of the test is skipped: there is no git");
        return;
    }
    let listed = list_files_there(&connection.clone().into(), &work, false).unwrap();
    assert_eq!(listed, [".gitignore", "notes.txt", "src/main.rs"]);
    // With those it ignores, as Go to File's Include ignored files asks.
    let listed = list_files_there(&connection.clone().into(), &work, true).unwrap();
    let all = [".gitignore", "notes.txt", "src/main.rs", "target/out.rs"];
    assert_eq!(listed, all);

    // In the window: Go to File has them, and one made there later the next time.
    let files = xm_ssh::SftpFiles::open(&connection).unwrap();
    let (workspace, cx) = open_new_window(cx);
    let opening = workspace.update_in(cx, |workspace, window, cx| {
        workspace.keep_remote(connection.clone(), window, cx);
        workspace.open_remote_folder(std::sync::Arc::new(files), "test", &work, window, cx)
    });
    let has_project = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, _| workspace.project().is_some())
    };
    wait_until(&workspace, "the project", cx, &has_project);
    drop(opening);
    cx.dispatch_action(GoToFile);
    expect_finder_rows(&[".gitignore", "notes.txt", "src/main.rs"], &workspace, cx);
    cx.simulate_keystrokes("escape");
    make(&work, &["src/new.rs"]);
    cx.dispatch_action(GoToFile);
    cx.simulate_input("new");
    expect_finder_rows(&["src/new.rs"], &workspace, cx);
    cx.simulate_keystrokes("enter");
    let shown = |cx: &mut gpui::VisualTestContext| active_tab(&workspace, cx).0 == "new.rs";
    wait_until(&workspace, "the file", cx, &shown);
    assert!(told(cx).is_empty());
}

#[gpui::test]
fn a_language_server_of_a_folder_of_another_machine_runs_there(cx: &mut TestAppContext) {
    let Some(server) = xm_ssh::test_server::Server::start("lsp") else {
        return;
    };
    let work = server.folder.join("work");
    std::fs::create_dir_all(work.join("app")).unwrap();
    std::fs::write(work.join("app/cards.toml"), "").unwrap();
    std::fs::write(work.join("app/a.card"), "one\ntwo\n").unwrap();
    let connection = server.open("test").unwrap();
    let files = xm_ssh::SftpFiles::open(&connection).unwrap();
    let (workspace, cx) = open_new_window(cx);
    cx.update(|_, cx| {
        declare_card_server(&[], cx);
        // And one whose program is not on that machine.
        let missing = DeclaredLanguageServer {
            owner: "cards".into(),
            owner_name: "Cards".into(),
            id: "missing-ls".into(),
            languages: vec!["card".into()],
            projects: vec!["deck".into()],
            program: "no-such-card-server".into(),
            args: Vec::new(),
            settings: None,
        };
        cx.default_global::<LanguageServerRegistry>()
            .register(missing);
    });
    let opening = workspace.update_in(cx, |workspace, window, cx| {
        workspace.keep_remote(connection.clone(), window, cx);
        workspace.open_remote_folder(std::sync::Arc::new(files), "test", &work, window, cx)
    });
    let has_project = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, _| workspace.project().is_some())
    };
    wait_until(&workspace, "the project", cx, &has_project);
    drop(opening);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_file(work.join("app/a.card"), window, cx);
    });

    // The root is found in the list the other machine gave, and the server is started
    // through the connection: its process here is ssh, and it is told of the document
    // by the path it has there.
    let process = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, _| {
            let told = |running: &&crate::language_servers::Running| !running.documents.is_empty();
            let running = workspace.language_servers.iter().find(told)?;
            Some(running.server.as_ref()?.process_id())
        })
    };
    expect_project_roots(&workspace, &[("app", "cards/deck")], cx);
    wait_until(&workspace, "the server", cx, &|cx| process(cx).is_some());
    let id = process(cx).unwrap().to_string();
    let program = std::process::Command::new("ps")
        .args(["-o", "comm=", "-p", &id])
        .output();
    let program = String::from_utf8_lossy(&program.unwrap().stdout)
        .trim()
        .to_owned();
    assert!(program.ends_with("ssh"), "{program}");

    // The one that is not there is said not to be installed on that machine.
    let missing = |cx: &mut gpui::VisualTestContext| {
        told(cx)
            .iter()
            .any(|text| text.contains("is not installed on test"))
    };
    wait_until(&workspace, "the server that is not there", cx, &missing);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.leave_folder(window, cx)
    });
}

#[gpui::test]
fn a_folder_in_a_container_is_opened_edited_saved_and_run_in(cx: &mut TestAppContext) {
    let Some(container) = xm_container::test_container::Running::start_kept("window") else {
        return;
    };
    container.run(&["mkdir", "-p", "/work/src"]);
    container.run(&[
        "sh",
        "-c",
        "echo there > /work/notes.txt; : > /work/src/main.rs",
    ]);
    let work = PathBuf::from("/work");
    let docker = xm_container::test_container::command();
    let connected = crate::remote_open::connect_container(docker, container.0.clone());
    let (remote, files, home) = connected.recv_blocking().unwrap().unwrap();
    assert_eq!(home, std::path::Path::new("/"));
    let listed = crate::remote_index::list_files_there(&remote, &work, false).unwrap();
    assert_eq!(listed, ["notes.txt", "src/main.rs"]);

    // A search there, where there is grep and no rg: text as it is typed is looked
    // for by grep, and anything else is said to need rg.
    let candidates = |text: &str, match_case: bool| {
        let query = xm_project::SearchQuery {
            text: text.into(),
            match_case,
            ..Default::default()
        };
        let programs = remote.programs();
        let find =
            crate::remote_search::candidates_there(programs, work.clone(), &query, "box".into());
        let mut named = Vec::new();
        find(&std::sync::atomic::AtomicBool::new(false), &mut |name| {
            named.push(name)
        })
        .map(|()| named)
    };
    assert_eq!(candidates("there", true), Ok(vec!["notes.txt".to_owned()]));
    assert_eq!(candidates("-e $(touch /work/made)", true), Ok(Vec::new()));
    assert_eq!(container.run(&["ls", "/work"]), "notes.txt\nsrc\n");
    // Ignoring case too, if it is all ASCII; and a link to a file is looked in.
    container.run(&["ln", "-s", "/work/notes.txt", "/work/src/link.txt"]);
    let both = ["notes.txt", "src/link.txt"].map(str::to_owned);
    let mut found = candidates("THERE", false).unwrap();
    found.sort();
    assert_eq!(found, both);
    container.run(&["rm", "/work/src/link.txt"]);
    let needs = candidates("th\u{e9}re", false).unwrap_err();
    assert!(
        needs.starts_with("Without rg (ripgrep) on box, only text"),
        "{needs}"
    );

    let (workspace, cx) = open_new_window(cx);
    let opening = workspace.update_in(cx, |workspace, window, cx| {
        workspace.keep_remote(remote, window, cx);
        workspace.open_remote_folder(files, "box", &work, window, cx)
    });
    let state =
        |cx: &mut gpui::VisualTestContext| workspace.read_with(cx, |it, _| it.remote_state());
    let status = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |it, _| it.remote_status().unwrap().to_string())
    };
    wait_until(&workspace, "the project", cx, &|cx| {
        workspace.read_with(cx, |workspace, _| workspace.project().is_some())
    });
    drop(opening);
    assert_eq!(status(cx), "Container: box");

    // Edited and saved in the container.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_file(work.join("notes.txt"), window, cx);
    });
    let text = |cx: &mut gpui::VisualTestContext| {
        workspace.update(cx, |workspace, cx| {
            let view = workspace.area.pane.read(cx).active_view()?.entity_id();
            Some(workspace.view_document(view, cx)?.read(cx).buffer().text())
        })
    };
    wait_until(&workspace, "the file", cx, &|cx| {
        text(cx).as_deref() == Some("there\n")
    });
    cx.simulate_input("edited ");
    cx.dispatch_action(Save);
    let saved = |container: &xm_container::test_container::Running| {
        container.run(&["cat", "/work/notes.txt"]) == "edited there\n"
    };
    wait_until(&workspace, "the save", cx, &|_| saved(&container));

    // A run configuration runs in it, in its folder, and a terminal would open there.
    let say = RunConfiguration {
        id: "say".into(),
        label: "Say".into(),
        program: "sh".into(),
        args: vec!["-c".into(), "pwd; hostname; exit 3".into()],
        cwd: None,
        env: Vec::new(),
        debug: None,
    };
    cx.update(|_, cx| {
        let all = cx.default_global::<RunConfigurations>();
        all.add_root("acme", &work);
        assert!(all.set("acme", &work, vec![say]));
    });
    assert!(workspace.update(cx, |workspace, cx| {
        workspace.start_run("acme", &work, "say", cx)
    }));
    let output = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        cx.update(|_, cx| {
            let channels = cx.default_global::<OutputChannels>();
            let mut all = channels.iter();
            let id = all.find(|(_, it)| it.as_ref() == "Run: Say");
            let id = id.map(|(id, _)| id.clone());
            id.and_then(|id| channels.text(&id)).unwrap_or_default()
        })
    };
    wait_until(&workspace, "its end", cx, &|cx| {
        output(cx).contains("Exited with code 3.")
    });
    let host = container.run(&["hostname"]);
    assert!(
        output(cx).contains(&format!("/work\n{host}")),
        "{}",
        output(cx)
    );
    let terminal = workspace.read_with(cx, |it, _| it.remote_terminal(Some(&work)));
    assert!(terminal.unwrap().1.contains(&container.0));

    // The container stops: the connection is lost, and said once. Started again, the
    // window is connected to it by itself, and saves.
    container.docker("stop");
    pass_time(6000, cx);
    wait_until(&workspace, "the loss", cx, &|cx| {
        state(cx) == crate::remote_state::RemoteState::NotConnected && !told(cx).is_empty()
    });
    assert!(told(cx)[0].starts_with("The connection to box was lost."));
    assert_eq!(status(cx), "Container: box (not connected)");
    container.docker("start");
    pass_time(10000, cx);
    wait_until(&workspace, "the connection", cx, &|cx| {
        state(cx) == crate::remote_state::RemoteState::Connected
    });
    cx.simulate_input("again ");
    cx.dispatch_action(Save);
    wait_until(&workspace, "the second save", cx, &|_| {
        container.run(&["cat", "/work/notes.txt"]) == "edited again there\n"
    });
    assert_eq!(told(cx).len(), 1);
}

#[gpui::test]
fn the_session_of_a_folder_of_another_machine_comes_back_and_is_its_own(cx: &mut TestAppContext) {
    let Some(server) = xm_ssh::test_server::Server::start("session") else {
        return;
    };
    let work = server.folder.join("work");
    std::fs::create_dir_all(&work).unwrap();
    for name in ["one.txt", "two.txt", "gone.txt"] {
        std::fs::write(work.join(name), name).unwrap();
    }
    let work = work.canonicalize().unwrap();
    let sessions = TestFolder::new("remote-sessions", &[]);
    cx.update(|cx| cx.set_global(SessionStore(sessions.0.clone())));
    let connection = server.open("test").unwrap();
    let open_there = |cx: &mut TestAppContext| {
        let files = xm_ssh::SftpFiles::open(&connection).unwrap();
        let (workspace, cx) = open_new_window(cx);
        let opening = workspace.update_in(cx, |workspace, window, cx| {
            workspace.keep_remote(connection.clone(), window, cx);
            workspace.open_remote_folder(std::sync::Arc::new(files), "test", &work, window, cx)
        });
        wait_until(&workspace, "the project", cx, &|cx| {
            workspace.read_with(cx, |workspace, _| workspace.project().is_some())
        });
        drop(opening);
        workspace
    };
    let open = |workspace: &Entity<Workspace>, cx: &mut TestAppContext| -> Vec<String> {
        cx.run_until_parked();
        workspace.read_with(cx, |workspace, _| {
            let names = workspace
                .open_files
                .iter()
                .map(|file| file.path.file_name());
            names
                .map(|name| name.unwrap().to_string_lossy().into_owned())
                .collect()
        })
    };

    let first = open_there(cx);
    assert_eq!(open(&first, cx), Vec::<String>::new());
    let window = cx.windows()[0];
    cx.update_window(window, |_, window, cx| {
        first.update(cx, |workspace, cx| {
            for name in ["one.txt", "gone.txt", "two.txt"] {
                workspace.open_file(work.join(name), window, cx);
            }
            workspace.toggle_breakpoint(&work.join("two.txt"), 0, cx);
            workspace.save_session(cx);
        });
    })
    .unwrap();
    let there = xm_project::Session::load_there(&sessions.0, "ssh:test", &work).unwrap();
    assert_eq!((there.tabs.len(), there.breakpoints.len()), (3, 1));
    // The same path on this machine has none.
    assert_eq!(xm_project::Session::load(&sessions.0, &work), None);

    // Opened again in another window: the files that are still there come back.
    std::fs::remove_file(work.join("gone.txt")).unwrap();
    let again = open_there(cx);
    let waited = std::time::Instant::now();
    while open(&again, cx).len() < 2 && waited.elapsed().as_secs() < 10 {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert_eq!(open(&again, cx), ["one.txt", "two.txt"]);
    let marked = again.read_with(cx, |workspace, _| {
        workspace.breakpoints.in_file(&work.join("two.txt")).len()
    });
    assert_eq!(marked, 1);
}

#[gpui::test]
fn the_folder_of_another_machine_is_reached_while_its_window_has_it(cx: &mut TestAppContext) {
    let Some(server) = xm_ssh::test_server::Server::start("reach") else {
        return;
    };
    let work = server.folder.join("work");
    std::fs::create_dir_all(work.join("src")).unwrap();
    std::fs::write(work.join("src/main.rs"), "fn main() {}").unwrap();
    let connection = server.open("test").unwrap();
    let files = xm_ssh::SftpFiles::open(&connection).unwrap();
    let (workspace, cx) = open_new_window(cx);
    let opening = workspace.update_in(cx, |workspace, window, cx| {
        workspace.keep_remote(connection.clone(), window, cx);
        workspace.open_remote_folder(std::sync::Arc::new(files), "test", &work, window, cx)
    });
    let has_project = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, _| workspace.project().is_some())
    };
    wait_until(&workspace, "the project", cx, &has_project);
    drop(opening);

    let reach = |path: &std::path::Path, cx: &mut gpui::VisualTestContext| {
        cx.update(|_, cx| cx.try_global::<crate::FoldersElsewhere>()?.of(path))
    };
    let root = workspace.read_with(cx, |workspace, _| {
        let project = workspace.project().unwrap();
        project.entry(project.root()).path().to_path_buf()
    });
    // What is in the folder is reached, and nothing beside it.
    assert!(reach(&server.folder, cx).is_none());
    let there = reach(&root.join("src"), cx).unwrap();
    assert_eq!(there.list(&root), Ok(vec!["src/main.rs".to_owned()]));
    let read = |there: &dyn xm_project::FolderElsewhere| {
        let files = there.files()?;
        futures::executor::block_on(files.read(&root.join("src/main.rs"), 100)).ok()
    };
    assert_eq!(read(&*there).unwrap(), b"fn main() {}");

    // The window leaves the folder: who was given it reaches nothing through it.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.leave_folder(window, cx)
    });
    assert!(reach(&root, cx).is_none());
    assert!(read(&*there).is_none());
    assert!(there.list(&root).is_err());
}

#[gpui::test]
fn a_run_configuration_of_a_folder_of_another_machine_runs_and_stops_there(
    cx: &mut TestAppContext,
) {
    let Some(server) = xm_ssh::test_server::Server::start("runs") else {
        return;
    };
    let work = server.folder.join("wo rk");
    std::fs::create_dir_all(&work).unwrap();
    let connection = server.open("test").unwrap();
    let files = xm_ssh::SftpFiles::open(&connection).unwrap();
    let (workspace, cx) = open_new_window(cx);
    let opening = workspace.update_in(cx, |workspace, window, cx| {
        workspace.keep_remote(connection.clone(), window, cx);
        workspace.open_remote_folder(std::sync::Arc::new(files), "test", &work, window, cx)
    });
    let has_project = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, _| workspace.project().is_some())
    };
    wait_until(&workspace, "the project", cx, &has_project);
    drop(opening);
    // A time to sleep that nothing else sleeps, to find it on that machine (this one).
    let mark = format!("sleep 5{:05}.25", std::process::id() % 100_000);
    let shell = |id: &str, script: &str| RunConfiguration {
        id: id.into(),
        label: id.to_uppercase(),
        program: "sh".into(),
        args: vec!["-c".into(), script.into()],
        cwd: None,
        env: vec![("XM_SAID".into(), "it's set".into())],
        debug: None,
    };
    let said = shell("say", "pwd; echo \"$XM_SAID\"; echo oops >&2; exit 3");
    let both = vec![said, shell("serve", &format!("{mark} & {mark}"))];
    cx.update(|_, cx| {
        let all = cx.default_global::<RunConfigurations>();
        all.add_root("acme", &work);
        assert!(all.set("acme", &work, both.clone()));
    });
    let runs = |cx: &mut gpui::VisualTestContext| -> Vec<String> {
        cx.run_until_parked();
        workspace.read_with(cx, |workspace, _| {
            let short = |run: &RunState| format!("{} {:?}", run.id, run.status);
            workspace.runs().map(short).collect()
        })
    };
    let output = |title: &str, cx: &mut gpui::VisualTestContext| {
        cx.update(|_, cx| {
            let channels = cx.default_global::<OutputChannels>();
            let mut all = channels.iter();
            let id = all
                .find(|(_, it)| it.as_ref() == title)
                .map(|(id, _)| id.clone());
            id.and_then(|id| channels.text(&id)).unwrap_or_default()
        })
    };
    let start = |id: &str, cx: &mut gpui::VisualTestContext| {
        workspace.update(cx, |workspace, cx| {
            workspace.start_run("acme", &work, id, cx)
        })
    };
    let running = || {
        let found = std::process::Command::new("pgrep")
            .args(["-f", &mark])
            .output();
        String::from_utf8_lossy(&found.unwrap().stdout)
            .lines()
            .count()
    };

    // It runs there, in the folder, with its variables; what it prints and how it ends
    // are in its output.
    assert!(start("say", cx));
    wait_until(&workspace, "its end", cx, &|cx| {
        runs(cx)[0] != "say Running"
    });
    let printed = output("Run: SAY", cx);
    assert!(
        printed.contains(&format!("{}\nit's set\n", work.display())),
        "{printed}"
    );
    assert!(
        printed.contains(
            "oops
"
        ) && printed.contains("Exited with code 3."),
        "{printed}"
    );

    // Stop ends it there, with what it started.
    assert!(start("serve", cx));
    wait_until(&workspace, "the program there", cx, &|_| running() >= 2);
    cx.simulate_keystrokes("ctrl-shift-f5");
    wait_until(&workspace, "its end", cx, &|cx| {
        runs(cx)[1] == "serve Stopped"
    });
    assert_eq!(running(), 0);
}

#[gpui::test]
fn a_recent_folder_of_another_machine_is_connected_to_and_opened_again(cx: &mut TestAppContext) {
    let Some(server) = xm_ssh::test_server::Server::start("recent-remote") else {
        return;
    };
    let work = server.folder.join("work");
    std::fs::create_dir_all(&work).unwrap();
    std::fs::write(work.join("one.txt"), "one").unwrap();
    let work = work.canonicalize().unwrap();
    let sessions = TestFolder::new("recent-remote-sessions", &[]);
    cx.update(|cx| {
        cx.set_global(SessionStore(sessions.0.clone()));
        cx.set_global(crate::RemoteSsh(server.ssh()));
        RecentFolders::init(cx);
    });
    let there = crate::remote_folder_argument(&format!("ssh://test{}", work.display())).unwrap();
    assert_eq!(there.ssh.as_deref(), Some("test"));
    assert_eq!((&there.folder, &there.container), (&work, &None));
    let label = format!("{} (SSH: test)", work.display());
    assert_eq!(crate::recent_label(&there), label);
    let open = |workspace: &Entity<Workspace>, cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, _| {
            let names = workspace.open_files.iter();
            let names = names.map(|file| file.path.file_name().unwrap().to_string_lossy());
            let names = names.map(|name| name.into_owned()).collect::<Vec<_>>();
            workspace.project().map(|_| names)
        })
    };
    {
        // As xmide started with it: connected to, and then the folder is the window's.
        let (first, cx) = open_new_window(cx);
        first.update_in(cx, |workspace, window, cx| {
            workspace.open_recent(&there, window, cx);
        });
        wait_until(&first, "the folder there", cx, &|cx| {
            open(&first, cx).is_some()
        });
        // It is listed with its machine, among those of this one.
        cx.update(|_, cx| assert_eq!(RecentFolders::folders(cx), std::slice::from_ref(&there)));
        let menu = first.read_with(cx, |workspace, cx| workspace.project_menu(cx));
        assert_eq!(menu[1].label().to_string(), label);
        first.update_in(cx, |workspace, window, cx| {
            workspace.open_file(work.join("one.txt"), window, cx);
            workspace.save_session(cx);
        });
    }

    // Chosen from the list in another window, with an ssh that connects to nothing:
    // the window says so, and nothing of the session is touched.
    let (second, cx) = open_new_window(cx);
    let no_ssh = xm_ssh::Ssh {
        program: "/usr/bin/false".into(),
        ..server.ssh()
    };
    cx.update(|_, cx| cx.set_global(crate::RemoteSsh(no_ssh)));
    cx.dispatch_action(OpenRecent(there.clone()));
    wait_until(&second, "what is said", cx, &|cx| !told(cx).is_empty());
    assert!(told(cx)[0].starts_with("test was not connected to: "));
    assert_eq!(open(&second, cx), None);
    let kept = xm_project::Session::load_there(&sessions.0, "ssh:test", &work).unwrap();
    assert_eq!(kept.tabs.len(), 1);
    cx.update(|_, cx| assert_eq!(RecentFolders::folders(cx), std::slice::from_ref(&there)));

    // Try Again, now that it can be connected to: the folder, and its tab, are back.
    cx.update(|_, cx| cx.set_global(crate::RemoteSsh(server.ssh())));
    let center = cx.update(|_, cx| NotificationCenter::global(cx));
    center.update(cx, |center, cx| {
        let (id, asked) = center.shown().next().unwrap();
        assert_eq!(asked.actions, ["Try Again"]);
        center.answer(id, 0, cx);
    });
    wait_until(&second, "the tab of the session", cx, &|cx| {
        open(&second, cx).is_some_and(|open| open == ["one.txt"])
    });

    // What is not a folder of another machine is a path of this one.
    for local in [
        "/work/site",
        "ssh://",
        "ssh://bad host/x",
        "ftp://host/x",
        "container:///x",
    ] {
        assert_eq!(crate::remote_folder_argument(local), None, "{local}");
    }
    let inside = crate::remote_folder_argument("container://builder/work/app").unwrap();
    assert_eq!(
        crate::recent_label(&inside),
        "/work/app (Container: builder)"
    );
    let root = crate::remote_folder_argument("ssh://ana@host:2222/").unwrap();
    assert_eq!(crate::recent_label(&root), "/ (SSH: ana@host:2222)");
}

#[gpui::test]
fn a_recent_folder_of_a_container_is_opened_again_by_the_name_of_the_container(
    cx: &mut TestAppContext,
) {
    let Some(container) = xm_container::test_container::Running::start("recent") else {
        return;
    };
    container.run(&["mkdir", "-p", "/work/src"]);
    let settings = TestFolder::new("container-recent", &["settings.toml"]);
    let settings = settings.0.join("settings.toml");
    let command = xm_container::test_container::program();
    std::fs::write(&settings, format!("containers.command = '{command}'\n")).unwrap();
    cx.update(|cx| {
        let mut registry = xm_settings::SettingsRegistry::default();
        crate::register_container_settings(&mut registry).unwrap();
        init_settings(registry, Some(settings.clone()), cx);
    });
    let name = &container.0;
    let there = crate::remote_folder_argument(&format!("container://{name}/work")).unwrap();
    let (workspace, cx) = open_new_window(cx);
    cx.dispatch_action(OpenRecent(there.clone()));
    wait_until(&workspace, "the folder there", cx, &|cx| {
        workspace.read_with(cx, |workspace, _| workspace.project().is_some())
    });
    assert_eq!(explorer_rows(&explorer_of(&workspace, cx), cx), ["src/"]);
    cx.update(|_, cx| assert_eq!(RecentFolders::folders(cx), std::slice::from_ref(&there)));

    // A folder that is not there: said, with the way to try again.
    let (other, cx) = open_new_window(cx);
    let gone = crate::remote_folder_argument(&format!("container://{name}/none")).unwrap();
    cx.dispatch_action(OpenRecent(gone));
    wait_until(&other, "what is said", cx, &|cx| !told(cx).is_empty());
    assert!(
        told(cx)[0].starts_with(&format!("/none on {name}: ")),
        "{:?}",
        told(cx)
    );
    let center = cx.update(|_, cx| NotificationCenter::global(cx));
    center.read_with(cx, |center, _| {
        assert_eq!(center.shown().next().unwrap().1.actions, ["Try Again"]);
    });
    cx.update(|_, cx| assert_eq!(RecentFolders::folders(cx), std::slice::from_ref(&there)));
}

#[gpui::test]
fn two_spellings_of_a_file_of_another_machine_are_one_file(cx: &mut TestAppContext) {
    let Some(server) = xm_ssh::test_server::Server::start("spellings") else {
        return;
    };
    let work = server.folder.join("work");
    std::fs::create_dir_all(work.join("src")).unwrap();
    std::fs::write(work.join("src/a.txt"), "there\n").unwrap();
    // A link beside the folder to a directory in it.
    std::os::unix::fs::symlink(work.join("src"), server.folder.join("link")).unwrap();
    let work = work.canonicalize().unwrap();
    let beside = work.parent().unwrap().to_path_buf();
    let connection = server.open("test").unwrap();
    let files = xm_ssh::SftpFiles::open(&connection).unwrap();
    let (workspace, cx) = open_new_window(cx);
    let opening = workspace.update_in(cx, |workspace, window, cx| {
        workspace.keep_remote(connection.clone(), window, cx);
        workspace.open_remote_folder(std::sync::Arc::new(files), "test", &work, window, cx)
    });
    wait_until(&workspace, "the project", cx, &|cx| {
        workspace.read_with(cx, |workspace, _| workspace.project().is_some())
    });
    drop(opening);
    let (real, linked) = (work.join("src/a.txt"), beside.join("link/a.txt"));
    let open = |path: &std::path::Path, cx: &mut gpui::VisualTestContext| {
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_file(path, window, cx)
        });
    };
    let tabs = |cx: &mut gpui::VisualTestContext| {
        workspace.update(cx, |workspace, cx| {
            workspace.forget_closed_tabs(cx);
            let paths = workspace.open_files.iter().map(|file| file.path.clone());
            paths.collect::<Vec<_>>()
        })
    };
    let known = |path: &std::path::Path, cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, _| {
            workspace.real_path(path).map(PathBuf::from)
        })
    };

    // Through a link: where it really is was asked of that machine, and is inside the
    // folder, as its path is not.
    open(&linked, cx);
    wait_until(&workspace, "where it is", cx, &|cx| {
        known(&linked, cx).is_some()
    });
    assert_eq!(known(&linked, cx), Some(real.clone()));
    assert_eq!(tabs(cx), std::slice::from_ref(&linked));
    let place = workspace.read_with(cx, |workspace, _| workspace.debug_place(&linked));
    assert_eq!(place, (real.clone(), work.clone()));

    // By its other name: for a moment it has a tab of its own, until that machine says
    // that it is the same file. Then there is one tab again, the first.
    open(&real, cx);
    wait_until(&workspace, "one tab", cx, &|cx| {
        known(&real, cx).is_some() && tabs(cx).len() == 1
    });
    assert_eq!(tabs(cx), std::slice::from_ref(&linked));
    workspace.read_with(cx, |workspace, _| {
        assert!(workspace.same_file(&linked, &real));
        assert!(!workspace.same_file(&linked, &work.join("src/none.txt")));
    });
    // Asked about before: it goes to the tab at once.
    open(&real, cx);
    assert_eq!(tabs(cx), [linked]);
}

#[gpui::test]
fn find_in_files_searches_a_folder_of_another_machine_and_stops_there_when_it_is_given_up(
    cx: &mut TestAppContext,
) {
    let Some(server) = xm_ssh::test_server::Server::start("panel-search") else {
        return;
    };
    let work = server.folder.join("work");
    std::fs::create_dir_all(work.join("src")).unwrap();
    std::fs::write(work.join("a.txt"), "a needle here\n").unwrap();
    std::fs::write(work.join("src/b.txt"), "none\nthe Needle\n").unwrap();
    std::os::unix::fs::symlink(work.join("a.txt"), work.join("src/link.txt")).unwrap();
    let connection = server.open("test").unwrap();
    let files = xm_ssh::SftpFiles::open(&connection).unwrap();
    let (workspace, cx) = open_new_window(cx);
    cx.update(|_, cx| cx.set_global(crate::RemoteSsh(server.ssh())));
    let opening = workspace.update_in(cx, |workspace, window, cx| {
        workspace.keep_remote(connection.clone(), window, cx);
        workspace.open_remote_folder(std::sync::Arc::new(files), "test", &work, window, cx)
    });
    wait_until(&workspace, "the project", cx, &|cx| {
        workspace.read_with(cx, |workspace, _| workspace.project().is_some())
    });
    drop(opening);
    // The programs of this machine that have `text` among their arguments: what looks
    // for it on the other one, which is this one too, and the ssh that started it.
    let looking = |text: &str| {
        let found = std::process::Command::new("pgrep")
            .args(["-f", text])
            .output();
        String::from_utf8_lossy(&found.unwrap().stdout)
            .lines()
            .count()
    };

    // From the panel: found there, read from there, shown as on this machine.
    cx.dispatch_action(crate::FindInFiles);
    cx.simulate_input("needle");
    let found = [
        "a.txt",
        "  1: a [needle] here",
        "src/b.txt",
        "  2: the [Needle]",
        "src/link.txt",
        "  1: a [needle] here",
    ];
    expect_search(&found, Some("3 results in 3 files"), &workspace, cx);

    // Replace, in a file that is not open: read, changed and written there.
    cx.dispatch_action(crate::ReplaceInFiles);
    let panel = search_panel(&workspace, cx);
    let [_, _, _, replace] = panel.read_with(cx, |panel, _| panel.fields());
    let document = replace.read_with(cx, |editor, _| editor.document().clone());
    document.update(cx, |document, cx| document.reload("thread", cx));
    cx.run_until_parked();
    panel.update(cx, |panel, cx| {
        panel.replace_rows(&[search_panel::Row::Line(1, 0)], cx)
    });
    let notice = |cx: &mut gpui::VisualTestContext| {
        panel.read_with(cx, |panel, _| panel.notice().map(str::to_string))
    };
    wait_until(&workspace, "what was replaced", cx, &|cx| {
        notice(cx).is_some()
    });
    let said = "Replaced 1 occurrence in 1 file; 1 file not open saved on disk.";
    assert_eq!(notice(cx).as_deref(), Some(said));
    // The panel stays, with what is left to replace.
    pass_time(3000, cx);
    workspace.read_with(cx, |workspace, _| {
        assert_eq!(
            workspace.active_panel().map(|id| id.as_ref()),
            Some(SearchPanel::ID)
        );
    });
    let there = std::fs::read_to_string(work.join("src/b.txt")).unwrap();
    assert_eq!(there, "none\nthe thread\n");

    // A file that is listed twice, by its name and by that of a link to it: replaced
    // under one, the row of the other, which no longer has that text, leaves too.
    let left = ["a.txt", "  1: a [needle\u{2192}thread] here"];
    let left = [&left[..], &["src/link.txt", left[1]]].concat();
    expect_search(&left, Some("2 results in 2 files"), &workspace, cx);
    panel.update(cx, |panel, cx| {
        panel.replace_rows(&[search_panel::Row::Line(1, 0)], cx)
    });
    wait_until(&workspace, "no row left", cx, &|cx| {
        !panel.read_with(cx, |panel, _| panel.has_results())
    });
    assert_eq!(notice(cx).as_deref(), Some(said));
    let there = std::fs::read_to_string(work.join("a.txt")).unwrap();
    assert_eq!(there, "a thread here\n");

    // What the panel does with a search it no longer waits for, as when another query
    // is typed: what is looked for on that machine, in a file that takes it several
    // seconds, is stopped there at once. (Here the panel's own wait would hold the test.)
    let lines = "nothing to find in this line of the file\n".repeat(1 << 14);
    let mut large = std::fs::File::create(work.join("large.txt")).unwrap();
    for _ in 0..768 {
        std::io::Write::write_all(&mut large, lines.as_bytes()).unwrap();
    }
    drop(large);
    // Text that nothing else on this machine has among its arguments.
    let sought = format!("xmide-sought-{}", std::process::id());
    let query = xm_project::SearchQuery {
        text: sought.clone(),
        ..Default::default()
    };
    let (root, there) = workspace.read_with(cx, |workspace, _| {
        let project = workspace.project().unwrap();
        let root = project.entry(project.root()).path().to_path_buf();
        (root, workspace.search_there(&query))
    });
    let (files, candidates) = there.unwrap().unwrap();
    let (scope, unsaved) = (xm_project::SearchScope::default(), HashMap::new());
    let search = xm_project::TextSearch::start_in(root, &query, &scope, unsaved, files, candidates);
    let mut search = search.unwrap();
    let stops = search.stops_when_dropped();
    let waiting = std::thread::spawn(move || search.next());
    let waited = std::time::Instant::now();
    while looking(&sought) == 0 {
        assert!(
            !waiting.is_finished(),
            "that machine was through the file too soon"
        );
        assert!(
            waited.elapsed().as_secs() < 20,
            "it was never looked for there"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    drop(stops);
    let waited = std::time::Instant::now();
    while looking(&sought) > 0 {
        assert!(
            waited.elapsed().as_secs() < 2,
            "it is still looked for there"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert_eq!(waiting.join().unwrap(), None);
}

#[gpui::test]
fn a_folder_of_another_machine_is_debugged_there(cx: &mut TestAppContext) {
    use serde_json::{Value, json};
    use xm_project::{Breakpoint, BreakpointState, DebugSessionId};

    let Some(server) = xm_ssh::test_server::Server::start("debug") else {
        return;
    };
    let folder = server.folder.canonicalize().unwrap();
    let (work, outside) = (folder.join("work"), folder.join("lib/b.card"));
    std::fs::create_dir_all(&work).unwrap();
    std::fs::create_dir_all(outside.parent().unwrap()).unwrap();
    std::fs::write(work.join("a.card"), "one\ntwo\n").unwrap();
    std::fs::write(&outside, "one\ntwo\nthree\nfour\n").unwrap();
    let (a, record, started) = (
        work.join("a.card"),
        folder.join("record"),
        folder.join("started"),
    );
    let connection = server.open("test").unwrap();
    let files = xm_ssh::SftpFiles::open(&connection).unwrap();
    let (workspace, cx) = open_new_window(cx);
    cx.update(|_, cx| {
        cx.set_global(crate::RemoteSsh(server.ssh()));
        let languages = cx.default_global::<LanguageIdRegistry>();
        languages.register("cards", "card", |name| name.ends_with(".card").then_some(5));
        cx.default_global::<BreakpointLanguages>()
            .register("cards", "card");
        let debugger = DeclaredDebugger {
            owner: "cards".into(),
            owner_name: "Cards".into(),
            id: "card-debug".into(),
            languages: vec!["card".into()],
            program: fake_debug_adapter().to_string_lossy().into_owned(),
            // The program stops on the third line of a file outside the folder.
            args: vec![
                format!("--record={}", record.display()),
                format!("--record-start={}", started.display()),
                format!("--stop={}:3", outside.display()),
            ],
            configurations: vec![DeclaredDebugConfiguration {
                name: "Debug card".into(),
                start: DebugStart::Launch,
                arguments: std::rc::Rc::new(
                    |variable| json!({ "program": variable("file"), "cwd": variable("root") }),
                ),
            }],
            launch: DebugLaunchFields::default(),
        };
        cx.default_global::<DebuggerRegistry>().register(debugger);
    });
    let opening = workspace.update_in(cx, |workspace, window, cx| {
        workspace.keep_remote(connection.clone(), window, cx);
        workspace.open_remote_folder(std::sync::Arc::new(files), "test", &work, window, cx)
    });
    wait_until(&workspace, "the project", cx, &|cx| {
        workspace.read_with(cx, |workspace, _| workspace.project().is_some())
    });
    drop(opening);
    let breakpoint = workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_file(&a, window, cx);
        workspace.set_breakpoint(&a, Breakpoint::at(1), cx)
    });
    let state = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, _| {
            workspace.breakpoints().state(DebugSessionId(1), breakpoint)
        })
    };
    let stop = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, _| workspace.debug_stop().cloned())
    };

    wait_until(&workspace, "the file", cx, &|cx| {
        workspace.read_with(cx, |workspace, cx| workspace.document_of(&a, cx).is_some())
    });

    // Started through the connection: the adapter is a program of that machine, in the
    // folder, and what it is given names the file and the folder as they are there.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.start_debugging(window, cx)
    });
    wait_until(&workspace, "the stop", cx, &|cx| {
        stop(cx).is_some_and(|stop| !stop.frames.is_empty())
            && state(cx) != BreakpointState::Unverified
    });
    let adapter = fake_debug_adapter().to_string_lossy().into_owned();
    let through = std::process::Command::new("pgrep")
        .args(["-fl", &adapter])
        .output()
        .unwrap();
    let through = String::from_utf8_lossy(&through.stdout).into_owned();
    let folder_text = server.folder.to_string_lossy().into_owned();
    let by_ssh = |line: &str| line.contains("ssh ") && line.contains(&folder_text);
    assert!(through.lines().any(by_ssh), "{through}");
    let text = |path: &std::path::Path| path.to_string_lossy().into_owned();
    let given: Value = serde_json::from_str(&std::fs::read_to_string(&started).unwrap()).unwrap();
    assert_eq!(given, json!({ "program": text(&a), "cwd": text(&work) }));

    // The breakpoint was sent with the path of that machine, and is as the adapter says.
    let record = std::fs::read_to_string(&record).unwrap();
    let sent: Value = serde_json::from_str(record.lines().next().unwrap()).unwrap();
    assert_eq!(sent["source"]["path"], json!(text(&a)));
    assert_eq!(sent["breakpoints"], json!([{ "line": 2 }]));
    assert_eq!(state(cx), BreakpointState::Verified { line: 1 });

    // Where it stopped is a file outside the folder: read from that machine, in a tab.
    let frames = stop(cx).unwrap().frames;
    assert_eq!(frames[0].file.as_deref(), Some(outside.as_path()));
    wait_until(&workspace, "the file it stopped in", cx, &|cx| {
        workspace.read_with(cx, |workspace, cx| {
            workspace.document_of(&outside, cx).is_some()
        })
    });
    let shown = workspace.update(cx, |workspace, cx| {
        let document = workspace.document_of(&outside, cx).unwrap();
        document.read(cx).buffer().text()
    });
    assert_eq!(shown, "one\ntwo\nthree\nfour\n");

    // Stopped, it ends there. Then, not connected, nothing is started: it says so.
    workspace.update(cx, |workspace, _| workspace.stop_debugging());
    wait_until(&workspace, "its end", cx, &|cx| {
        workspace.read_with(cx, |workspace, _| workspace.debug_sessions().is_empty())
    });
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.disconnect_remote(cx);
        workspace.start_debugging(window, cx);
    });
    let said = told(cx);
    let why = "test is not connected. Reconnect, in the status bar, and try again.";
    assert_eq!(said.last().map(String::as_str), Some(why), "{said:?}");
}

#[gpui::test]
fn the_tests_of_a_folder_of_another_machine_are_asked_of_their_providers(cx: &mut TestAppContext) {
    use std::{cell::RefCell, rc::Rc};

    let Some(server) = xm_ssh::test_server::Server::start("tests-there") else {
        return;
    };
    let work = server.folder.canonicalize().unwrap().join("work");
    let deck = work.join("box");
    let cards = deck.join("cards.toml");
    std::fs::create_dir_all(&deck).unwrap();
    std::fs::write(&cards, "deck\nace\nking\n").unwrap();
    let connection = server.open("test").unwrap();
    let files = xm_ssh::SftpFiles::open(&connection).unwrap();
    let (workspace, cx) = open_new_window(cx);
    let asked: Rc<RefCell<Vec<TestRequest>>> = Rc::default();
    cx.update(|_, cx| {
        cx.set_global(crate::RemoteSsh(server.ssh()));
        let registry = cx.default_global::<ProjectKindRegistry>();
        let marks = |name: &str| name == "cards.toml";
        registry.register("acme", "cards", marks).unwrap();
        let asked = asked.clone();
        let ask = move |request, _: &mut App| asked.borrow_mut().push(request);
        let tests = cx.default_global::<Tests>();
        tests.register("acme", vec!["cards".into()], ask).unwrap();
    });
    let opening = workspace.update_in(cx, |workspace, window, cx| {
        workspace.keep_remote(connection.clone(), window, cx);
        workspace.open_remote_folder(std::sync::Arc::new(files), "test", &work, window, cx)
    });
    // Only what the window does by itself every `WATCH_INTERVAL`: nothing here asks it to
    // look for the roots or their tests.
    let wait = |what: &str,
                cx: &mut gpui::VisualTestContext,
                done: &dyn Fn(&mut gpui::VisualTestContext) -> bool| {
        let start = std::time::Instant::now();
        loop {
            cx.executor().advance_clock(project::WATCH_INTERVAL);
            cx.run_until_parked();
            if done(cx) {
                return;
            }
            assert!(start.elapsed().as_secs() < 20, "waiting for {what}");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    };

    // The root there is in the model, and its provider asked for its tests, with the
    // folder as it is on that machine.
    wait("the provider to be asked", cx, &|_| {
        !asked.borrow().is_empty()
    });
    drop(opening);
    let discover = TestRequest::Discover {
        root: deck.clone(),
        kind: "cards".into(),
    };
    assert_eq!(asked.borrow()[0], discover);
    let roots = workspace.read_with(cx, |workspace, _| {
        let root = |(owner, root): (&str, &std::path::Path)| (owner.to_string(), root.to_owned());
        workspace.test_roots().map(root).collect::<Vec<_>>()
    });
    assert_eq!(roots, [("acme".to_string(), deck.clone())]);

    // What the provider answers is the tests of the window; one is gone to in its file,
    // which is read from that machine, and has its marker there.
    let ace = TestItem {
        id: "ace".into(),
        parent: None,
        label: "Ace".into(),
        file: Some(cards.clone()),
        line: Some(1),
    };
    cx.update(|_, cx| {
        let tests = cx.global_mut::<Tests>().explorer_mut();
        assert!(tests.set_items("acme", &deck, vec![ace.clone()]));
    });
    workspace.update_in(cx, |workspace, window, cx| {
        // Not there yet: the file is being read, and the cursor goes to the line after.
        workspace.go_to_test("acme", &deck, "ace", window, cx)
    });
    let marked = |cx: &mut gpui::VisualTestContext| {
        let document = workspace.read_with(cx, |workspace, cx| workspace.document_of(&cards, cx));
        let lines = document.map(|document| {
            document.read_with(cx, |document, _| {
                let markers = document.gutter_markers(TEST_MARKERS);
                markers.iter().map(|marker| marker.line).collect::<Vec<_>>()
            })
        });
        lines.unwrap_or_default()
    };
    wait("the marker of the test", cx, &|cx| marked(cx) == [1]);
    let text = workspace.read_with(cx, |workspace, cx| {
        let document = workspace.document_of(&cards, cx).unwrap();
        document.read(cx).buffer().text()
    });
    assert_eq!(text, "deck\nace\nking\n");

    // A run is asked of the provider with that folder; a file saved there has the
    // provider asked again for the tests.
    asked.borrow_mut().clear();
    let run = cx.update(|_, cx| run_tests("acme", &deck, vec!["ace".into()], cx));
    let run = run.expect("a run");
    let request = TestRequest::Run {
        run,
        root: deck.clone(),
        tests: vec!["ace".into()],
    };
    assert_eq!(*asked.borrow(), [request]);
    cx.update(|_, cx| assert!(finish_test_run("acme", run, cx)));
    asked.borrow_mut().clear();
    cx.simulate_input("queen\n");
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.save_active_tab(window, cx);
    });
    wait("the provider to be asked again", cx, &|_| {
        asked.borrow().contains(&discover)
    });
    // Written on the line of the test, where the cursor was put.
    let written = std::fs::read_to_string(&cards).unwrap();
    assert_eq!(written, "deck\nqueen\nace\nking\n");
}
