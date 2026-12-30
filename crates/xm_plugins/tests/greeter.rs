//! The fixture plugin's greeter view and its greeting-card editor, end to end: the real
//! component on the plugin thread, its panels in a window.

use std::{
    cell::RefCell,
    collections::BTreeSet,
    env, fs,
    path::{Path, PathBuf},
    process::Command,
    rc::Rc,
    sync::OnceLock,
    thread,
    time::{Duration, Instant},
};

use gpui::{
    AnyView, Context, Entity, Modifiers, Render, TestAppContext, VisualTestContext, WeakEntity,
    Window, div, prelude::*,
};
use xm_actions::{ActionRegistry, Keymap};
use xm_editor::{Document, Editor};
use xm_plugin_api::MANIFEST_FILE;
use xm_plugins::{PluginViewPanel, Plugins};
use xm_ui_tree::NodeKind;
use xm_workspace::{
    BottomPanelRegistry, BuildEditorView, BuildPanelView, CustomEditorRegistry, EditorRequest,
    LanguageIdRegistry, LanguageServerState, Notification, NotificationCenter, OwnerIcons,
    ProjectKindRegistry, SecondarySidePanelRegistry, SessionStore, SidePanelRegistry,
    SourceControl, Tests, Workspace, breakpoints_allowed, highlight_code, language_id,
    run_message_action,
};

#[path = "../../xm_plugin_host/tests/common/mod.rs"]
mod common;

/// A window's content: the panel under test.
struct Host(Option<AnyView>);

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().children(self.0.clone())
    }
}

/// Lets the plugin thread work until `done`. It is a real thread, so this waits for it.
fn wait_for(
    what: &str,
    cx: &mut TestAppContext,
    mut done: impl FnMut(&mut TestAppContext) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
        cx.run_until_parked();
        if done(cx) {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        thread::sleep(Duration::from_millis(10));
    }
}

/// A window's workspace with a tab and the docks, as after something was opened in it.
fn workspace_with_docks(window: &mut Window, cx: &mut Context<Workspace>) -> Workspace {
    let mut workspace = Workspace::new(window, cx);
    workspace.open_untitled_tab(window, cx);
    workspace.toggle_side_dock(cx);
    workspace.toggle_secondary_side_dock(cx);
    workspace.toggle_bottom_dock(cx);
    workspace
}

fn click(selector: &'static str, cx: &mut VisualTestContext) {
    let bounds = cx.debug_bounds(selector).expect("the node is drawn");
    cx.simulate_click(bounds.center(), Modifiers::default());
}

/// Starts the IDE's side of the plugins on a plugins folder and waits for those in it.
fn start(plugins_dir: &Path, cx: &mut TestAppContext) {
    cx.update(|cx| {
        xm_theme::init(cx);
        let mut registry = ActionRegistry::new();
        xm_editor::register_actions(&mut registry).unwrap();
        xm_plugins::register_actions(&mut registry).unwrap();
        let keymap = xm_editor::bind_default_keys(Keymap::new());
        keymap.install(&registry, cx).unwrap();
        cx.set_global(registry);
        cx.set_global(keymap);
        xm_plugins::init_in(Some(plugins_dir.to_owned()), cx);
    });
    wait_for("the plugins", cx, |cx| {
        cx.update(|cx| cx.global::<Plugins>().is_ready())
    });
}

/// How the greeter's side panel is built, once the plugin has contributed it.
fn greeter_panel(cx: &mut TestAppContext) -> Option<BuildPanelView> {
    cx.update(|cx| {
        let registry = cx.try_global::<SidePanelRegistry>()?;
        Some(registry.get("xmide.hello.greeter")?.build_view.clone())
    })
}

/// The notifications on screen, as `level source: text`.
fn notifications(cx: &mut TestAppContext) -> Vec<String> {
    cx.update(|cx| {
        let center = NotificationCenter::global(cx);
        let center = center.read(cx);
        let line = |(_, shown): (u64, &Notification)| {
            format!("{:?} {}: {}", shown.level, shown.source, shown.text)
        };
        center.shown().map(line).collect()
    })
}

#[gpui::test]
fn a_plugin_is_installed_from_a_folder_and_reloaded(cx: &mut TestAppContext) {
    let plugins_dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("xm-plugins-install");
    let _ = fs::remove_dir_all(&plugins_dir);
    start(&plugins_dir, cx);
    assert!(greeter_panel(cx).is_none());

    // A folder that holds no plugin is refused, with the reason.
    let empty = plugins_dir.join("../xm-plugins-install-empty");
    fs::create_dir_all(&empty).unwrap();
    cx.update(|cx| xm_plugins::install_from_folder(empty, cx))
        .detach();
    wait_for("the refusal", cx, |cx| !notifications(cx).is_empty());
    let refusal = &notifications(cx)[0];
    assert!(
        refusal.starts_with("Error Plugins: ")
            && refusal.contains("was not installed: cannot read xmide-plugin.toml"),
        "{refusal}"
    );

    // The fixture, here with icons: one half red, and a blue one for dark themes.
    let source = plugins_dir.join("../xm-plugins-install-source");
    let icon = |fill: &str, width: u32| {
        format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 2 2">
            <rect width="{width}" height="2" fill="{fill}"/></svg>"#
        )
    };
    fs::create_dir_all(source.join("images")).unwrap();
    fs::write(source.join("icon.svg"), icon("#ff0000", 1)).unwrap();
    fs::write(source.join("images/dark.svg"), icon("#0000ff", 2)).unwrap();
    let fixture = common::fixture_folder();
    fs::copy(fixture.join(common::WASM), source.join(common::WASM)).unwrap();
    let manifest = fs::read_to_string(fixture.join(MANIFEST_FILE)).unwrap();
    let icons = "icon = \"icon.svg\"\nicon_dark = \"images/dark.svg\"\n";
    fs::write(source.join(MANIFEST_FILE), format!("{icons}{manifest}")).unwrap();

    // It is copied into the plugins folder under its id, and started.
    cx.update(|cx| xm_plugins::install_from_folder(source.clone(), cx))
        .detach();
    wait_for("the plugin", cx, |cx| greeter_panel(cx).is_some());
    let installed = plugins_dir.join("xmide.hello");
    assert!(installed.join(MANIFEST_FILE).is_file() && installed.join(common::WASM).is_file());
    cx.update(|cx| {
        let active = cx.global::<Plugins>().active();
        assert_eq!(active.len(), 1);
        assert_eq!(active[0].folder, installed);
        // Ready to draw: GPUI wants blue, green, red, alpha.
        let icon = cx.global::<OwnerIcons>().get("xmide.hello").unwrap();
        assert_eq!(icon.light.size(0), gpui::size(64.into(), 64.into()));
        let (light, dark) = (icon.light.as_bytes(0).unwrap(), icon.dark.as_bytes(0));
        assert_eq!(light[..4], [0, 0, 255, 255]);
        assert_eq!(light[63 * 4..64 * 4], [0, 0, 0, 0]);
        assert_eq!(dark.unwrap()[..4], [255, 0, 0, 255]);
        let registry = cx.global::<ActionRegistry>();
        assert!(registry.get("xmide.hello.say-hello").is_some());
    });
    let hello =
        xm_plugin_api::Manifest::parse(&fs::read_to_string(installed.join(MANIFEST_FILE)).unwrap())
            .unwrap();
    let installed_note = format!("Info Plugins: Installed {} {}.", hello.name, hello.version);
    assert_eq!(
        notifications(cx)[1..],
        *std::slice::from_ref(&installed_note)
    );

    // Reloaded, and installed over itself: each time the plugin is a new one, and its view
    // works.
    let (host, cx) = cx.add_window_view(|_, _| Host(None));
    let mut build = greeter_panel(cx).unwrap();
    for again in ["reload", "install"] {
        match again {
            "reload" => cx.update(|_, cx| xm_plugins::reload(cx)),
            _ => cx
                .update(|_, cx| xm_plugins::install_from_folder(source.clone(), cx))
                .detach(),
        }
        wait_for("the new plugin", cx, |cx| {
            greeter_panel(cx).is_some_and(|new| !Rc::ptr_eq(&new, &build))
        });
        build = greeter_panel(cx).unwrap();
        let panel = host.update_in(cx, |host, window, cx| {
            let view = build(WeakEntity::new_invalid(), window, cx);
            host.0 = Some(view.clone());
            cx.notify();
            view.downcast::<PluginViewPanel>().ok().unwrap()
        });
        let greeting = |cx: &mut TestAppContext| {
            panel.read_with(cx, |panel, cx| Some(panel.tree(cx)?.node(4)?.kind.clone()))
        };
        wait_for("the tree", cx, |cx| greeting(cx).is_some());
        click("ui-node-2", cx);
        cx.simulate_input(again);
        click("ui-node-3", cx);
        // Only what was typed into this one: the one before is gone.
        let greeted = Some(NodeKind::Text(format!("Hello, {again}")));
        wait_for("the greeting", cx, |cx| greeting(cx) == greeted);
    }
    cx.update(|_, cx| assert_eq!(cx.global::<Plugins>().active().len(), 1));
    assert_eq!(
        notifications(cx)[2..],
        [
            "Info Plugins: Reloading 1 plugin.".to_owned(),
            installed_note
        ]
    );
}

/// The capabilities the user is asked about before a plugin is installed (decision-80).
#[gpui::test]
fn a_plugin_that_runs_programs_is_installed_only_if_the_user_allows_it(cx: &mut TestAppContext) {
    let plugins_dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("xm-plugins-allow");
    let source = plugins_dir.join("../xm-plugins-allow-source");
    let _ = fs::remove_dir_all(&plugins_dir);
    fs::create_dir_all(&source).unwrap();
    let write = |capabilities: &str| {
        let manifest = format!(
            "id = \"acme.tools\"\nname = \"Tools\"\nversion = \"0.1.0\"\n\
             api_version = \"0.1\"\ncapabilities = [{capabilities}]\n"
        );
        fs::write(source.join(MANIFEST_FILE), manifest).unwrap();
    };
    let install = |cx: &mut TestAppContext| {
        cx.update(|cx| xm_plugins::install_from_folder(source.clone(), cx))
            .detach();
    };
    let installed = plugins_dir.join("acme.tools").join(MANIFEST_FILE);
    start(&plugins_dir, cx);

    // With no window there is nobody to ask.
    write("\"process\"");
    install(cx);
    wait_for("the refusal", cx, |cx| !notifications(cx).is_empty());
    let refusal = notifications(cx).remove(0);
    assert!(
        refusal.contains("there is no window to ask in"),
        "{refusal}"
    );
    assert!(!installed.exists());

    let (_, cx) = cx.add_window_view(|_, _| Host(None));
    let active = |cx: &mut TestAppContext| cx.update(|cx| cx.global::<Plugins>().active().len());
    for answer in ["Cancel", "Install"] {
        install(cx);
        wait_for("the question", cx, |cx| cx.has_pending_prompt());
        let (message, detail) = cx.pending_prompt().unwrap();
        assert_eq!(message, "Install 'Tools'?");
        assert!(
            detail.starts_with("The plugin acme.tools asks to:") && detail.contains("Run programs"),
            "{detail}"
        );
        // Nothing is there before the answer.
        assert!(!installed.exists() && active(cx) == 0);
        cx.simulate_prompt_answer(answer);
        cx.run_until_parked();
        assert!(answer == "Install" || !installed.exists());
    }
    wait_for("the plugin", cx, |cx| active(cx) == 1);

    // One that wants the same asks nothing; one that wants more asks for that alone.
    let manifest = source.join(MANIFEST_FILE);
    let newer = fs::read_to_string(&manifest).unwrap();
    fs::write(&manifest, newer.replace("\"0.1.0\"", "\"0.2.0\"")).unwrap();
    install(cx);
    wait_for("the second install", cx, |cx| notifications(cx).len() == 3);
    assert!(!cx.has_pending_prompt());
    // Told once it is in its folder: the one before can still be there then, and goes later.
    wait_for("the new plugin", cx, |cx| {
        cx.update(|cx| {
            let active = cx.global::<Plugins>().active().first();
            active.is_some_and(|it| it.manifest.version == "0.2.0")
        })
    });
    write("\"process\", \"network\", \"text\"");
    install(cx);
    wait_for("the question", cx, |cx| cx.has_pending_prompt());
    let (message, detail) = cx.pending_prompt().unwrap();
    assert_eq!(message, "Update 'Tools'?");
    assert!(
        detail.contains("Use the network") && !detail.contains("Run programs"),
        "{detail}"
    );
    // The text of what they write is something the user is told of, and where it can go.
    let given = "Be given the text of the files you write in";
    assert!(detail.contains(given), "{detail}");
    let sends = "It also runs programs and uses the network, so it can send that text elsewhere";
    assert!(detail.contains(sends), "{detail}");
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    // Also when that is all that is new, and running programs was allowed before.
    write("\"process\", \"text\"");
    install(cx);
    wait_for("the question", cx, |cx| cx.has_pending_prompt());
    let (_, detail) = cx.pending_prompt().unwrap();
    assert_eq!(detail.matches('•').count(), 1, "{detail}");
    let sends = "It also runs programs, so it can send that text elsewhere";
    assert!(detail.contains(sends), "{detail}");
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    let kept = fs::read_to_string(&installed).unwrap();
    assert!(!kept.contains("network") && active(cx) == 1);

    // One that has the text already asks for what can send it: both are said.
    write("\"text\"");
    install(cx);
    wait_for("the question", cx, |cx| cx.has_pending_prompt());
    let (_, detail) = cx.pending_prompt().unwrap();
    assert!(
        detail.contains(given) && !detail.contains("send"),
        "{detail}"
    );
    cx.simulate_prompt_answer("Update");
    wait_for("the plugin with the text", cx, |cx| {
        cx.update(|cx| {
            let active = cx.global::<Plugins>().active().first();
            active.is_some_and(|it| it.manifest.capabilities == [xm_plugin_api::Capability::Text])
        })
    });
    write("\"text\", \"network\"");
    install(cx);
    wait_for("the question", cx, |cx| cx.has_pending_prompt());
    let (_, detail) = cx.pending_prompt().unwrap();
    assert_eq!(detail.matches('•').count(), 2, "{detail}");
    let sends = "It also uses the network, so it can send that text elsewhere";
    assert!(detail.contains("Use the network"), "{detail}");
    assert!(detail.contains(given) && detail.contains(sends), "{detail}");
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
}

#[gpui::test]
fn the_greeter_panel_shows_the_plugins_tree_and_greets(cx: &mut TestAppContext) {
    let plugins_dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("xm-plugins-greeter");
    let folder = plugins_dir.join("hello");
    fs::create_dir_all(&folder).unwrap();
    for file in [MANIFEST_FILE, common::WASM] {
        fs::copy(common::fixture_folder().join(file), folder.join(file)).unwrap();
    }
    start(&plugins_dir, cx);

    // The view is a side panel; showing it asks the plugin for its tree.
    let build = cx.update(|cx| {
        let registry = cx.global::<SidePanelRegistry>();
        let panel = registry.get("xmide.hello.greeter").expect("a side panel");
        assert_eq!(panel.title.as_ref(), "Greeter");
        panel.build_view.clone()
    });
    let (host, cx) = cx.add_window_view(|_, _| Host(None));
    let panel = host.update_in(cx, |host, window, cx| {
        let view = build(WeakEntity::new_invalid(), window, cx);
        host.0 = Some(view.clone());
        cx.notify();
        view.downcast::<PluginViewPanel>().ok().unwrap()
    });
    assert_eq!(
        panel.read_with(cx, |panel, _| panel.message()),
        Some("Loading…")
    );
    let greeting = |cx: &mut TestAppContext| {
        panel.read_with(cx, |panel, cx| Some(panel.tree(cx)?.node(4)?.kind.clone()))
    };
    wait_for("the tree", cx, |cx| greeting(cx).is_some());
    assert_eq!(greeting(cx), Some(NodeKind::Text(String::new())));

    // What is typed and clicked reaches the plugin, and its patch changes the panel.
    click("ui-node-2", cx);
    cx.simulate_input("Ada");
    click("ui-node-3", cx);
    let greeted = Some(NodeKind::Text("Hello, Ada".into()));
    wait_for("the greeting", cx, |cx| greeting(cx) == greeted);

    // It counts on the badges of its views, shown or not, and takes them away.
    let badges = |cx: &mut TestAppContext| {
        cx.update(|cx| {
            let side = cx.global::<SidePanelRegistry>().get("xmide.hello.greeter");
            let secondary = cx.global::<SecondarySidePanelRegistry>();
            let secondary = secondary.get("xmide.hello.companion");
            let bottom = cx.global::<BottomPanelRegistry>();
            let bottom = bottom.get("xmide.hello.footnote");
            [side, secondary, bottom].map(|panel| panel.unwrap().badge)
        })
    };
    let run = |command: &str, cx: &mut TestAppContext| {
        cx.update(|cx| {
            Plugins::run_command("xmide.hello", command, cx);
        });
    };
    run("count-badges", cx);
    run("count-badges", cx);
    wait_for("the badges", cx, |cx| badges(cx) == [Some(2); 3]);
    run("clear-badges", cx);
    wait_for("no badges", cx, |cx| badges(cx) == [None; 3]);
}

#[gpui::test]
fn the_buttons_of_a_view_are_in_its_panels_header_and_run_their_commands(cx: &mut TestAppContext) {
    let plugins_dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("xm-plugins-buttons");
    let folder = plugins_dir.join("hello");
    fs::create_dir_all(&folder).unwrap();
    for file in [MANIFEST_FILE, common::WASM] {
        fs::copy(common::fixture_folder().join(file), folder.join(file)).unwrap();
    }
    start(&plugins_dir, cx);
    let badge = |cx: &mut TestAppContext| {
        cx.update(|cx| {
            let panel = cx.global::<SidePanelRegistry>().get("xmide.hello.greeter");
            panel.unwrap().badge
        })
    };
    let titles = cx.update(|cx| {
        let panel = cx.global::<SidePanelRegistry>().get("xmide.hello.greeter");
        let buttons = panel.unwrap().buttons.iter();
        buttons.map(|b| b.title.to_string()).collect::<Vec<_>>()
    });
    // Its own title, and that of the command.
    assert_eq!(titles, ["Add One to the Badges", "Hello: Clear the Badges"]);
    let (_workspace, cx) = cx.add_window_view(workspace_with_docks);
    cx.run_until_parked();
    click("xmide.hello.greeter.count-badges", cx);
    wait_for("the badge", cx, |cx| badge(cx) == Some(1));
    click("xmide.hello.greeter.clear-badges", cx);
    wait_for("no badge", cx, |cx| badge(cx).is_none());
}

/// How a tab of the editor that `*.greeting` files open in is built, once a plugin has
/// contributed one.
#[gpui::test]
fn a_view_for_the_bottom_panel_is_a_tab_of_the_bottom_dock(cx: &mut TestAppContext) {
    let plugins_dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("xm-plugins-bottom");
    let folder = plugins_dir.join("hello");
    fs::create_dir_all(&folder).unwrap();
    for file in [MANIFEST_FILE, common::WASM] {
        fs::copy(common::fixture_folder().join(file), folder.join(file)).unwrap();
    }
    start(&plugins_dir, cx);
    let (workspace, cx) = cx.add_window_view(workspace_with_docks);
    // Only the bottom dock stays: the plugin's other views have nodes with the same ids.
    workspace.update(cx, |workspace, cx| {
        workspace.toggle_secondary_side_dock(cx);
        workspace.toggle_side_dock(cx);
    });
    let active = |cx: &mut TestAppContext| {
        workspace.read_with(cx, |workspace, _| {
            workspace.active_bottom_panel().map(ToString::to_string)
        })
    };

    // The view the manifest places there is the dock's panel, behind a tab with its title,
    // and the plugin's tree is drawn under the tab.
    wait_for("the plugin's panel", cx, |cx| {
        active(cx).as_deref() == Some("xmide.hello.footnote")
    });
    wait_for("the plugin's tree", cx, |cx| {
        let window = cx.windows()[0];
        let mut cx = VisualTestContext::from_window(window, cx);
        cx.debug_bounds("ui-node-3").is_some()
    });
    let tab = cx
        .debug_bounds("dock-tab-xmide.hello.footnote")
        .expect("a tab");
    let greet = cx.debug_bounds("ui-node-3").unwrap();
    assert!(greet.top() >= tab.bottom(), "{greet:?} under {tab:?}");

    // Without the plugin the dock has no panel.
    cx.update(|_, cx| {
        fs::remove_dir_all(&folder).unwrap();
        xm_plugins::reload(cx);
    });
    wait_for("the panel to go", cx, |cx| active(cx).is_none());
}

fn card_editor(cx: &mut TestAppContext) -> Option<BuildEditorView> {
    cx.update(|cx| {
        let registry = cx.try_global::<CustomEditorRegistry>()?;
        assert!(registry.default_for(Path::new("/work/a.txt")).is_none());
        let editor = registry.default_for(Path::new("/work/a.greeting"))?;
        assert_eq!(
            (editor.id.as_ref(), editor.title.as_ref()),
            ("xmide.hello.greeting-card", "Greeting Card")
        );
        Some(editor.build_view.clone())
    })
}

#[gpui::test]
fn a_plugin_editor_is_an_instance_per_tab_closed_with_its_tab(cx: &mut TestAppContext) {
    let plugins_dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("xm-plugins-editor");
    let folder = plugins_dir.join("hello");
    fs::create_dir_all(&folder).unwrap();
    for file in [MANIFEST_FILE, common::WASM] {
        fs::copy(common::fixture_folder().join(file), folder.join(file)).unwrap();
    }
    start(&plugins_dir, cx);
    let build = card_editor(cx).expect("the plugin's editor is registered");

    // What a tab would show, put in a window in place of the one before.
    let (host, cx) = cx.add_window_view(|_, _| Host(None));
    let open = |build: &BuildEditorView, path: &str, cx: &mut VisualTestContext| {
        host.update_in(cx, |host, window, cx| {
            let built = build(Path::new(path), None, window, cx);
            host.0 = Some(built.view.clone());
            cx.notify();
            built.view.downcast::<PluginViewPanel>().ok().unwrap()
        })
    };
    // The text of nodes 3 (the path, then the signatures) and 4 (how many cards are open).
    let texts = |panel: &Entity<PluginViewPanel>, cx: &mut TestAppContext| {
        panel.read_with(cx, |panel, cx| {
            let text = |node| match panel.tree(cx)?.node(node)?.kind.clone() {
                NodeKind::Text(text) => Some(text),
                _ => None,
            };
            text(3).zip(text(4))
        })
    };
    let shows = |panel: &Entity<PluginViewPanel>, line: &str, open: &str| {
        let (panel, expected) = (panel.clone(), Some((line.to_owned(), open.to_owned())));
        move |cx: &mut TestAppContext| texts(&panel, cx) == expected
    };

    // The plugin is asked to open the editor for the file, and its clicks change that tab.
    let first = open(&build, "/work/a.greeting", cx);
    let path_line = "greeting-card: /work/a.greeting";
    wait_for("the first card", cx, shows(&first, path_line, "1 open"));
    click("ui-node-2", cx);
    wait_for(
        "the signature",
        cx,
        shows(&first, "Signed 1 times", "1 open"),
    );

    // The same file in a second tab is another instance, with its own state.
    let second = open(&build, "/work/a.greeting", cx);
    wait_for("the second card", cx, shows(&second, path_line, "2 open"));
    assert!(shows(&first, "Signed 1 times", "1 open")(cx));

    // A tab that is gone closes its instance: the plugin has one card less.
    // (The window lets go of what it drew one frame late, so it is drawn once more.)
    drop(first);
    host.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    let third = open(&build, "/work/b.greeting", cx);
    let other_line = "greeting-card: /work/b.greeting";
    wait_for("the third card", cx, shows(&third, other_line, "2 open"));

    // Reloaded: the editor is registered anew, by a plugin that has no card open.
    cx.update(|_, cx| xm_plugins::reload(cx));
    wait_for("the new plugin", cx, |cx| {
        card_editor(cx).is_some_and(|new| !Rc::ptr_eq(&new, &build))
    });
    let build = card_editor(cx).unwrap();
    let fresh = open(&build, "/work/b.greeting", cx);
    wait_for("the new card", cx, shows(&fresh, other_line, "1 open"));
    assert!(shows(&second, path_line, "2 open")(cx));
    assert!(
        notifications(cx)
            .iter()
            .all(|note| note.starts_with("Info "))
    );
}

#[gpui::test]
fn a_text_editor_of_a_plugin_shows_the_document_and_edits_it(cx: &mut TestAppContext) {
    let plugins_dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("xm-plugins-text-editor");
    let folder = plugins_dir.join("hello");
    fs::create_dir_all(&folder).unwrap();
    for file in [MANIFEST_FILE, common::WASM] {
        fs::copy(common::fixture_folder().join(file), folder.join(file)).unwrap();
    }
    start(&plugins_dir, cx);
    let build = cx.update(|cx| {
        let registry = cx.global::<CustomEditorRegistry>();
        let editor = registry
            .get("xmide.hello.greeting-text")
            .expect("the editor");
        assert!(editor.text_backed && !editor.is_default);
        editor.build_view.clone()
    });
    let document = cx.new(|_| Document::new("Happy birthday".into()));
    let (host, cx) = cx.add_window_view(|_, _| Host(None));
    let panel = host.update_in(cx, |host, window, cx| {
        let built = build(Path::new("/work/a.greeting"), Some(&document), window, cx);
        host.0 = Some(built.view.clone());
        cx.notify();
        built.view.downcast::<PluginViewPanel>().ok().unwrap()
    });
    // Node 3: the text the plugin was last given, after its version.
    let shows = |expected: &'static str| {
        let panel = panel.clone();
        move |cx: &mut TestAppContext| {
            panel.read_with(cx, |panel, cx| {
                let kind = panel
                    .tree(cx)
                    .and_then(|tree| Some(tree.node(3)?.kind.clone()));
                matches!(kind, Some(NodeKind::Text(text)) if text == expected)
            })
        }
    };
    let state = |cx: &mut TestAppContext| {
        document.read_with(cx, |document, _| {
            (document.buffer().text(), document.is_modified())
        })
    };

    // The plugin is given the text when the tab opens.
    wait_for("the text", cx, shows("v0: Happy birthday"));

    // Its edit is made in the document, which is then modified, and comes back as a text.
    click("ui-node-2", cx);
    wait_for("the signature", cx, shows("v1: Happy birthday -- signed"));
    assert_eq!(state(cx), ("Happy birthday -- signed".into(), true));

    // Undo takes the plugin's edit back, and a change from elsewhere arrives the same way.
    document.update(cx, |document, cx| document.undo(cx));
    wait_for("the undo", cx, shows("v2: Happy birthday"));
    assert_eq!(state(cx), ("Happy birthday".into(), false));
    document.update(cx, |document, cx| document.replace(&[(0..5, "Merry")], cx));
    wait_for("the other change", cx, shows("v3: Merry birthday"));

    // The tab is gone: the plugin is no longer told, and the document is nobody's to edit.
    drop(panel);
    host.update(cx, |host, cx| {
        host.0 = None;
        cx.notify();
    });
    cx.run_until_parked();
    document.update(cx, |document, cx| document.replace(&[(0..0, "!")], cx));
    cx.run_until_parked();
    assert!(notifications(cx).is_empty(), "{:?}", notifications(cx));
}

#[gpui::test]
fn a_plugin_editor_reports_unsaved_changes_and_answers_requests(cx: &mut TestAppContext) {
    use std::cell::RefCell;
    let plugins_dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("xm-plugins-editor-data");
    let folder = plugins_dir.join("hello");
    fs::create_dir_all(&folder).unwrap();
    for file in [MANIFEST_FILE, common::WASM] {
        fs::copy(common::fixture_folder().join(file), folder.join(file)).unwrap();
    }
    start(&plugins_dir, cx);
    let build = card_editor(cx).expect("the plugin's editor is registered");
    let card = plugins_dir.join("a.greeting");
    fs::write(&card, "Happy birthday").unwrap();
    let (host, cx) = cx.add_window_view(|_, _| Host(None));
    let (panel, data, moved) = host.update_in(cx, |host, window, cx| {
        let built = build(&card, None, window, cx);
        host.0 = Some(built.view.clone());
        cx.notify();
        let panel = built.view.downcast::<PluginViewPanel>().ok().unwrap();
        let data = built.data.expect("an editor that keeps its data");
        (panel, data, built.moved.expect("an editor told of renames"))
    });
    // Node 3: how many times the card was signed. With whether the plugin said it has
    // unsaved changes.
    let shows = |expected: &'static str, modified: bool| {
        let (panel, data) = (panel.clone(), data.clone());
        move |cx: &mut TestAppContext| {
            let kind = panel.read_with(cx, |panel, cx| {
                panel
                    .tree(cx)
                    .and_then(|tree| Some(tree.node(3)?.kind.clone()))
            });
            let is_modified = data.read_with(cx, |data, _| data.is_modified());
            matches!(kind, Some(NodeKind::Text(text)) if text == expected)
                && is_modified == modified
        }
    };
    // Asks the editor as the workspace would, and waits for the plugin's answer.
    let ask = |request: EditorRequest, cx: &mut VisualTestContext| {
        let answer = Rc::new(RefCell::new(None));
        let (asked, answered) = (data.clone(), answer.clone());
        cx.update(|_, cx| {
            let asking = asked.update(cx, |data, cx| data.ask(request, cx));
            cx.spawn(async move |_| *answered.borrow_mut() = Some(asking.await))
                .detach();
        });
        wait_for("the answer", cx, |_| answer.borrow().is_some());
        answer.take().unwrap()
    };
    wait_for("the card", cx, |cx| {
        panel.read_with(cx, |panel, cx| panel.tree(cx).is_some())
    });

    // A signature is an unsaved change, which Undo takes back.
    click("ui-node-2", cx);
    wait_for("the signature", cx, shows("Signed 1 times", true));
    assert_eq!(ask(EditorRequest::Undo, cx), Ok(()));
    wait_for("the undo", cx, shows("Signed 0 times", false));
    assert_eq!(ask(EditorRequest::Redo, cx), Ok(()));
    wait_for("the redo", cx, shows("Signed 1 times", true));
    // Saving writes the file, which the plugin does through the host.
    assert_eq!(ask(EditorRequest::Save, cx), Ok(()));
    assert_eq!(fs::read_to_string(&card).unwrap(), "Signed 1 times\n");

    // The plugin's reason for not saving comes back as it is; reloading reads the file.
    click("ui-node-2", cx);
    click("ui-node-2", cx);
    wait_for("three signatures", cx, shows("Signed 3 times", true));
    let refused = Err("a card takes two signatures at most".to_string());
    assert_eq!(ask(EditorRequest::Save, cx), refused);
    assert_eq!(ask(EditorRequest::Reload, cx), Ok(()));
    wait_for("the reload", cx, shows("Signed 1 times", true));

    // The file was renamed: the next save goes where it is now.
    let renamed = plugins_dir.join("b.greeting");
    fs::rename(&card, &renamed).unwrap();
    cx.update(|_, cx| moved(&renamed, cx));
    assert_eq!(ask(EditorRequest::Save, cx), Ok(()));
    assert_eq!(fs::read_to_string(&renamed).unwrap(), "Signed 1 times\n");
    assert!(!card.exists());

    // The plugin is gone: a request is answered all the same.
    cx.update(|_, cx| xm_plugins::reload(cx));
    wait_for("the new plugin", cx, |cx| {
        card_editor(cx).is_some_and(|new| !Rc::ptr_eq(&new, &build))
    });
    let answer = ask(EditorRequest::Save, cx);
    assert!(answer.is_err(), "{answer:?}");
}

#[gpui::test]
fn a_plugin_opens_retitles_focuses_and_closes_a_view_tab(cx: &mut TestAppContext) {
    let plugins_dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("xm-plugins-view-tab");
    let folder = plugins_dir.join("hello");
    fs::create_dir_all(&folder).unwrap();
    for file in [MANIFEST_FILE, common::WASM] {
        fs::copy(common::fixture_folder().join(file), folder.join(file)).unwrap();
    }
    start(&plugins_dir, cx);
    let (workspace, cx) = cx.add_window_view(workspace_with_docks);
    // The docks on the right and at the bottom go: the plugin's panels there have nodes
    // with the ids of the card's.
    workspace.update(cx, |workspace, cx| {
        workspace.toggle_secondary_side_dock(cx);
        workspace.toggle_bottom_dock(cx);
    });
    let run = |command: &str, cx: &mut VisualTestContext| {
        cx.update(|_, cx| Plugins::run_command("xmide.hello", command, cx));
    };
    // The tabs of the only pane: the active one's index, and every title with a star if
    // the tab is marked as modified.
    let tabs = |cx: &mut TestAppContext| {
        workspace.read_with(cx, |workspace, cx| {
            let pane = workspace.pane().read(cx);
            let title = |index| {
                let star = if pane.is_tab_modified(index) { "*" } else { "" };
                format!("{}{star}", pane.title(index).unwrap())
            };
            let titles: Vec<_> = (0..pane.tab_count()).map(title).collect();
            (pane.active_index(), titles.join(", "))
        })
    };
    let shows = |active: usize, titles: &'static str| {
        move |cx: &mut TestAppContext| tabs(cx) == (Some(active), titles.to_owned())
    };

    // Pictures cross from the plugin as they are in its files, and are drawn at their size
    // or at the width it asks for.
    run("open-pictures", cx);
    wait_for("the pictures", cx, shows(1, "Untitled-1, Pictures"));
    for (selector, width, height) in [
        ("ui-node-2", 120.0, 60.0),
        ("ui-node-3", 240.0, 120.0),
        ("ui-node-4", 240.0, 120.0),
    ] {
        let size = gpui::size(gpui::px(width), gpui::px(height));
        let drawn = |cx: &mut VisualTestContext| cx.debug_bounds(selector).map(|it| it.size);
        let start = Instant::now();
        while drawn(cx) != Some(size) {
            assert!(start.elapsed() < Duration::from_secs(60), "{:?}", drawn(cx));
            cx.run_until_parked();
            thread::sleep(Duration::from_millis(10));
        }
    }
    workspace.update(cx, |workspace, cx| {
        let pane = workspace.pane().clone();
        pane.update(cx, |pane, cx| pane.request_close_active_tab(cx));
    });

    // A canvas of the plugin takes the whole tab.
    run("open-drawing", cx);
    wait_for("the drawing", cx, shows(1, "Untitled-1, Drawing"));
    let drawing = cx.debug_bounds("ui-node-1").unwrap().size;
    assert!(drawing.height > gpui::px(100.0), "{drawing:?}");
    // The plugin is told that size, and draws again for it: its first line, the one across
    // the chart, ends 20 points before the right edge.
    let end = f32::from(drawing.width) - 20.0;
    wait_for("the drawing for its size", cx, |cx| {
        let view = workspace.read_with(cx, |workspace, cx| {
            let view = workspace.pane().read(cx).active_view().unwrap().clone();
            view.downcast::<PluginViewPanel>().ok().unwrap()
        });
        view.read_with(cx, |view, cx| {
            let NodeKind::Canvas(canvas) = &view.tree(cx).unwrap().node(1).unwrap().kind else {
                return false;
            };
            let mut lines = canvas.commands.iter().filter_map(|command| match command {
                xm_ui_tree::Command::Path {
                    steps, fill: None, ..
                } => steps.last(),
                _ => None,
            });
            let last = lines.next();
            matches!(last, Some(xm_ui_tree::PathStep::LineTo(to)) if (to.x - end).abs() < 0.1)
        })
    });
    // A box of it is dragged 60 points to the right and 30 down.
    let corner = cx.debug_bounds("ui-node-1").unwrap().origin;
    let at = |x, y| corner + gpui::point(gpui::px(x), gpui::px(y));
    let (left, none) = (gpui::MouseButton::Left, gpui::Modifiers::default());
    cx.simulate_mouse_down(at(50.0, 240.0), left, none);
    cx.simulate_mouse_move(at(80.0, 250.0), Some(left), none);
    cx.simulate_mouse_move(at(110.0, 270.0), Some(left), none);
    cx.simulate_mouse_up(at(110.0, 270.0), left, none);
    wait_for("the box where it was dropped", cx, |cx| {
        let view = workspace.read_with(cx, |workspace, cx| {
            let view = workspace.pane().read(cx).active_view().unwrap().clone();
            view.downcast::<PluginViewPanel>().ok().unwrap()
        });
        view.read_with(cx, |view, cx| {
            let NodeKind::Canvas(canvas) = &view.tree(cx).unwrap().node(1).unwrap().kind else {
                return false;
            };
            let dropped = xm_ui_tree::Position { x: 100.0, y: 260.0 };
            canvas.commands.iter().any(|command| {
                matches!(command, xm_ui_tree::Command::Rectangle { origin, .. }
                    if *origin == dropped)
            })
        })
    });
    workspace.update(cx, |workspace, cx| {
        let pane = workspace.pane().clone();
        pane.update(cx, |pane, cx| pane.request_close_active_tab(cx));
    });

    // A link of a markdown text that is not for the system is the plugin's to follow.
    run("open-notes", cx);
    wait_for("the notes", cx, shows(1, "Untitled-1, Notes"));
    let notes = cx.debug_bounds("ui-node-1").unwrap();
    let on_link = notes.origin + gpui::point(gpui::px(4.0), gpui::px(8.0));
    cx.simulate_click(on_link, gpui::Modifiers::default());
    wait_for("the link", cx, shows(1, "Untitled-1, other.md"));
    workspace.update(cx, |workspace, cx| {
        let pane = workspace.pane().clone();
        pane.update(cx, |pane, cx| pane.request_close_active_tab(cx));
    });

    // A text to read, as long as they come, has the keys of an editor as it opens.
    run("open-listing", cx);
    wait_for("the listing", cx, shows(1, "Untitled-1, Listing"));
    cx.run_until_parked();
    let listing = cx.update(|window, cx| {
        let pane = workspace.read(cx).pane().read(cx);
        let view = pane.active_view().unwrap().clone();
        let panel = view.downcast::<PluginViewPanel>().ok().unwrap();
        let tree = panel.read(cx).tree_view().unwrap().read(cx);
        let editor = tree.code_editor(3).unwrap().clone();
        assert!(gpui::Focusable::focus_handle(&editor, cx).is_focused(window));
        editor
    });
    listing.read_with(cx, |editor, _| {
        assert!(editor.is_read_only());
        assert_eq!(editor.buffer().line_count(), 100_001);
    });
    workspace.update(cx, |workspace, cx| {
        let pane = workspace.pane().clone();
        pane.update(cx, |pane, cx| pane.request_close_active_tab(cx));
    });

    // The plugin's command opens a tab in the window, with the plugin's tree in it.
    run("open-card", cx);
    wait_for("the tab", cx, shows(1, "Untitled-1, Card"));
    let card = workspace.read_with(cx, |workspace, cx| {
        let view = workspace.pane().read(cx).active_view().unwrap().clone();
        view.downcast::<PluginViewPanel>().ok().unwrap()
    });
    let line = card.read_with(cx, |card, cx| {
        card.tree(cx).unwrap().node(3).unwrap().kind.clone()
    });
    assert_eq!(line, NodeKind::Text("A card of its own".into()));

    // A click there reaches the plugin, which retitles the tab and has unsaved changes.
    click("ui-node-2", cx);
    wait_for("the signature", cx, shows(1, "Untitled-1, Card (1)*"));

    // The user goes elsewhere; the plugin brings its tab back to the front.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_untitled_tab(window, cx)
    });
    assert!(shows(2, "Untitled-1, Card (1)*, Untitled-2")(cx));
    run("focus-card", cx);
    wait_for(
        "the focus",
        cx,
        shows(1, "Untitled-1, Card (1)*, Untitled-2"),
    );

    // The plugin closes it, unsaved changes or not, and is told that it is closed: the
    // next card is the only one it has.
    drop(card);
    run("close-card", cx);
    wait_for("the close", cx, shows(1, "Untitled-1, Untitled-2"));
    run("open-card", cx);
    wait_for("another tab", cx, shows(2, "Untitled-1, Untitled-2, Card"));
    let open = |cx: &mut TestAppContext| {
        workspace.read_with(cx, |workspace, cx| {
            let view = workspace.pane().read(cx).active_view()?.clone();
            let card = view.downcast::<PluginViewPanel>().ok()?;
            Some(card.read(cx).tree(cx)?.node(4)?.kind.clone())
        })
    };
    assert_eq!(open(cx), Some(NodeKind::Text("1 open".into())));

    // Signed, it has unsaved changes: closing asks, and Save reaches the plugin, which
    // has no file to write. The tab stays, with the reason on screen.
    let close = |cx: &mut VisualTestContext| {
        workspace.update_in(cx, |workspace, window, cx| {
            let view = workspace.pane().read(cx).active_view().unwrap().entity_id();
            workspace.request_close(view, window, cx);
        });
        assert!(cx.has_pending_prompt());
    };
    click("ui-node-2", cx);
    wait_for(
        "the change",
        cx,
        shows(2, "Untitled-1, Untitled-2, Card (1)*"),
    );
    close(cx);
    cx.simulate_prompt_answer("Save");
    wait_for("the plugin's answer", cx, |cx| cx.has_pending_prompt());
    cx.simulate_prompt_answer("Ok");
    cx.run_until_parked();
    assert!(shows(2, "Untitled-1, Untitled-2, Card (1)*")(cx));

    // Closed by the user, the plugin forgets it too: there is no card left to go to.
    close(cx);
    cx.simulate_prompt_answer("Don't Save");
    wait_for("the user's close", cx, shows(1, "Untitled-1, Untitled-2"));
    run("focus-card", cx);
    wait_for("the refusal", cx, |cx| {
        notifications(cx)
            .iter()
            .any(|note| note.contains("no card is open in a tab"))
    });
}

#[gpui::test]
fn a_view_tab_with_a_state_comes_back_when_its_folder_is_opened_again(cx: &mut TestAppContext) {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("xm-plugins-restore-tab");
    let _ = fs::remove_dir_all(&root);
    let (plugins_dir, sessions, project) = (root.join("plugins"), root.join("s"), root.join("p"));
    fs::create_dir_all(plugins_dir.join("hello")).unwrap();
    fs::create_dir_all(&project).unwrap();
    for file in [MANIFEST_FILE, common::WASM] {
        let installed = plugins_dir.join("hello").join(file);
        fs::copy(common::fixture_folder().join(file), installed).unwrap();
    }
    cx.update(|cx| cx.set_global(SessionStore(sessions.clone())));
    start(&plugins_dir, cx);
    // A window on the folder, without the docks that have nodes with the card's ids.
    let open = |cx: &mut TestAppContext| {
        let (workspace, cx) = cx.add_window_view(workspace_with_docks);
        workspace.update_in(cx, |workspace, window, cx| {
            // Opening a folder in a new window shows them.
            workspace.open_folder(&project, window, cx).unwrap();
            workspace.toggle_secondary_side_dock(cx);
            workspace.toggle_bottom_dock(cx);
        });
        (workspace, cx.window_handle())
    };
    // The tabs of a window, the active one in brackets, and the line of the active card.
    let shown = |workspace: &Entity<Workspace>, cx: &mut TestAppContext| {
        workspace.read_with(cx, |workspace, cx| {
            let pane = workspace.pane().read(cx);
            let title = |index| match pane.active_index() == Some(index) {
                true => format!("[{}]", pane.title(index).unwrap()),
                false => pane.title(index).unwrap().to_string(),
            };
            let titles: Vec<_> = (0..pane.tab_count()).map(title).collect();
            let card = pane.active_view().cloned();
            let card = card.and_then(|view| view.downcast::<PluginViewPanel>().ok());
            let line = card.and_then(|card| match &card.read(cx).tree(cx)?.node(3)?.kind {
                NodeKind::Text(line) => Some(line.clone()),
                _ => None,
            });
            (titles.join(", "), line.unwrap_or_default())
        })
    };
    // What is written down for the folder: its one session file, beside the recent folders.
    let session_file = || {
        let files = fs::read_dir(&sessions).ok()?.flatten();
        let mut files = files.map(|file| file.path());
        files.find(|file| !file.ends_with("recent.toml"))
    };
    let session = || fs::read_to_string(session_file()?).ok();

    // Signed, the card has a state: it is in the folder's session, with its plugin.
    let (first, window) = open(cx);
    cx.update(|cx| Plugins::run_command("xmide.hello", "open-card", cx));
    wait_for("the tab", cx, |cx| {
        shown(&first, cx).0 == "Untitled-1, [Card]"
    });
    click("ui-node-2", &mut VisualTestContext::from_window(window, cx));
    wait_for("the state", cx, |_| {
        session().is_some_and(|session| session.contains("state = \"1\""))
    });
    let written = session().unwrap();
    assert!(written.contains("owner = \"xmide.hello\""), "{written}");
    assert!(written.contains("title = \"Card (1)\""), "{written}");

    // The folder is opened again: the plugin makes the card again from that state, and
    // the user is in it as before.
    let (again, _) = open(cx);
    let restored = (
        "Untitled-1, [Card (1)]".to_owned(),
        "Signed 1 times".to_owned(),
    );
    wait_for("the restored tab", cx, |cx| shown(&again, cx) == restored);

    // A state the plugin cannot read: the user is told, and there is no tab.
    let unreadable = written.replace("state = \"1\"", "state = \"many\"");
    fs::write(session_file().unwrap(), unreadable).unwrap();
    let (third, _) = open(cx);
    wait_for("the refusal", cx, |cx| {
        let refused = "The tab \"Card (1)\" was not opened again";
        notifications(cx).iter().any(|note| note.contains(refused))
    });
    assert_eq!(shown(&third, cx).0, "[Untitled-1]");

    // Closed, the card leaves the session.
    cx.update(|cx| Plugins::run_command("xmide.hello", "close-card", cx));
    wait_for("the close", cx, |cx| shown(&again, cx).0 == "[Untitled-1]");
    wait_for("the session", cx, |_| {
        session().is_some_and(|session| !session.contains("owner"))
    });
}

#[gpui::test]
fn a_test_of_a_plugin_is_debugged_in_the_window_that_has_its_root(cx: &mut TestAppContext) {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("xm-plugins-debug-test");
    let _ = fs::remove_dir_all(&root);
    let (hello, project) = (root.join("plugins/hello"), root.join("p"));
    let fixture = common::fixture_folder();
    fs::create_dir_all(&hello).unwrap();
    fs::create_dir_all(&project).unwrap();
    for file in [common::WASM, MANIFEST_FILE] {
        fs::copy(fixture.join(file), hello.join(file)).unwrap();
    }
    fs::write(project.join("cards.toml"), "").unwrap();
    let project = project.canonicalize().unwrap();
    start(&root.join("plugins"), cx);

    let (workspace, cx) = cx.add_window_view(workspace_with_docks);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&project, window, cx).unwrap();
    });
    let found = |cx: &mut TestAppContext| {
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        cx.update(|cx| {
            let tests = cx.try_global::<Tests>()?;
            tests
                .explorer()
                .root("xmide.hello", &project)?
                .item("deck::ace")?;
            Some(())
        })
        .is_some()
    };
    wait_for("the tests of the project", cx, found);

    // The plugin says the ace is debugged with a debugger nobody has: the window that
    // has the root tells the user so, which is as far as it goes without one.
    let run = cx.update(|_, cx| xm_workspace::debug_test("xmide.hello", &project, "deck::ace", cx));
    let run = run.expect("the plugin debugs its tests");
    let told = "Info Debug: Ace is debugged with cards-debug, which is not installed.";
    wait_for("what the plugin says to debug", cx, |cx| {
        notifications(cx).iter().any(|it| it == told)
    });
    // The run is over, with what its build printed, and nothing is being debugged.
    let over = |cx: &mut TestAppContext| {
        cx.update(|cx| {
            let run = cx.global::<Tests>().explorer().run(run)?;
            Some((run.is_finished(), run.output().to_string()))
        })
    };
    wait_for("the end of the run", cx, |cx| {
        over(cx) == Some((true, "printing deck::ace\n".to_string()))
    });
    assert!(workspace.read_with(cx, |workspace, _| workspace.debug_sessions().is_empty()));

    // The king cannot be debugged: its run only ends, and nothing more is told.
    let run =
        cx.update(|_, cx| xm_workspace::debug_test("xmide.hello", &project, "deck::king", cx));
    let run = run.expect("a run");
    wait_for("the end of the king's run", cx, |cx| {
        cx.update(|cx| {
            let run = cx.global::<Tests>().explorer().run(run);
            run.is_some_and(|run| run.is_finished())
        })
    });
    assert_eq!(notifications(cx).len(), 1);

    // Another folder is opened: the plugin is told that the project is closed.
    let other = root.join("other");
    fs::create_dir_all(&other).unwrap();
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&other, window, cx).unwrap();
    });
    let told = format!(
        "Info Hello: Closed the cards in {}: its files are out of reach",
        project.display()
    );
    let mut seen = Vec::new();
    wait_for("the plugin to know", cx, |cx| {
        seen = notifications(cx);
        seen.len() > 1
    });
    assert_eq!(seen[1..], [told]);
}

#[gpui::test]
fn the_project_kinds_of_the_installed_plugins_have_their_roots_found(cx: &mut TestAppContext) {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("xm-plugins-project-kinds");
    let _ = fs::remove_dir_all(&root);
    let (plugins_dir, project) = (root.join("plugins"), root.join("p"));
    // The fixture, and the same plugin under another id that knows projects by another file.
    let (hello, other) = (plugins_dir.join("hello"), plugins_dir.join("other"));
    let fixture = common::fixture_folder();
    for folder in [&hello, &other] {
        fs::create_dir_all(folder).unwrap();
        fs::copy(fixture.join(common::WASM), folder.join(common::WASM)).unwrap();
    }
    let manifest = fs::read_to_string(fixture.join(MANIFEST_FILE)).unwrap();
    fs::write(hello.join(MANIFEST_FILE), &manifest).unwrap();
    let manifest = manifest
        .replace("id = \"xmide.hello\"", "id = \"xmide.other\"")
        // And by one more, which marks only a folder that is in no project of the kind.
        .replace(
            "markers = [\"cards.toml\"]",
            "markers = [\"decks.toml\"]\nouter-markers = [\"readme.md\"]",
        );
    assert!(manifest.contains("outer-markers"));
    fs::write(other.join(MANIFEST_FILE), manifest).unwrap();
    for file in [
        "cards.toml",
        "box/cards.toml",
        "box/decks.toml",
        "box/inner/readme.md",
        "notes/readme.md",
        "notes/more/readme.md",
    ] {
        fs::create_dir_all(project.join(file).parent().unwrap()).unwrap();
        fs::write(project.join(file), "").unwrap();
    }

    start(&plugins_dir, cx);
    // Each plugin's kinds are in the registry under its id.
    let kinds = |cx: &mut TestAppContext| {
        cx.update(|cx| {
            let registry = cx.try_global::<ProjectKindRegistry>();
            let kinds = registry.into_iter().flat_map(ProjectKindRegistry::iter);
            let mut kinds: Vec<_> = kinds
                .map(|kind| format!("{}/{}", kind.owner, kind.id))
                .collect();
            kinds.sort();
            kinds
        })
    };
    assert_eq!(kinds(cx), ["xmide.hello/cards", "xmide.other/cards"]);

    let (workspace, cx) = cx.add_window_view(workspace_with_docks);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&project, window, cx).unwrap();
    });
    // The roots, as `path: owner/kind`, once the workspace has looked again.
    let roots = |cx: &mut TestAppContext| {
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        workspace.read_with(cx, |workspace, _| {
            let roots = workspace.project_roots();
            let mut roots: Vec<_> = roots
                .iter()
                .map(|root| format!("{}: {}/{}", root.path, root.owner, root.kind))
                .collect();
            roots.sort();
            roots
        })
    };
    // The roots of both plugins, in one folder and in one of its folders.
    let both = [
        ": xmide.hello/cards",
        "box: xmide.hello/cards",
        "box: xmide.other/cards",
        "notes: xmide.other/cards",
    ];
    wait_for("the roots of both plugins", cx, |cx| roots(cx) == both);

    // A plugin that is gone takes its kinds with it, and their roots.
    cx.update(|_, cx| {
        fs::remove_dir_all(&other).unwrap();
        xm_plugins::reload(cx);
    });
    wait_for("the roots of one plugin", cx, |cx| roots(cx) == both[..2]);
    assert_eq!(kinds(cx), ["xmide.hello/cards"]);
}

#[gpui::test]
fn the_repositories_of_a_provider_are_opened_and_what_it_says_is_kept(cx: &mut TestAppContext) {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("xm-plugins-repositories");
    let _ = fs::remove_dir_all(&root);
    let (plugins_dir, project) = (root.join("plugins"), root.join("p"));
    let hello = plugins_dir.join("hello");
    fs::create_dir_all(&hello).unwrap();
    let fixture = common::fixture_folder();
    for file in [common::WASM, MANIFEST_FILE] {
        fs::copy(fixture.join(file), hello.join(file)).unwrap();
    }
    for file in [".deck", "spare/a.pile", "notes/readme.md"] {
        fs::create_dir_all(project.join(file).parent().unwrap()).unwrap();
        fs::write(project.join(file), "").unwrap();
    }
    start(&plugins_dir, cx);
    let (workspace, cx) = cx.add_window_view(workspace_with_docks);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&project, window, cx).unwrap();
    });
    // Each as `name (parent) head`.
    let deck = |it: &xm_scm::Repository| {
        let info = it.info.as_ref()?;
        let parent = info.parent.as_ref().and_then(|it| it.file_name());
        let head = &info.head.as_ref()?.name;
        Some(format!("{} ({parent:?}) {head}", info.name))
    };
    let decks = |cx: &mut TestAppContext| {
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        workspace.read_with(cx, |workspace, cx| {
            let all = workspace.repositories(cx).filter_map(deck);
            all.collect::<Vec<_>>()
        })
    };
    // Each time the plugin says what changed in a deck: which, and the files of each group. The
    // next time may come before the test looks again.
    let said = Rc::new(RefCell::new(BTreeSet::new()));
    let hears = said.clone();
    let _hears = cx.update(|_, cx| {
        cx.observe_global::<SourceControl>(move |cx| {
            for it in cx.global::<SourceControl>().repositories().iter() {
                let files: Vec<_> = it.groups.iter().map(|it| it.files.len()).collect();
                hears.borrow_mut().insert((deck(it), it.revision, files));
            }
        })
    });
    // How often it was told of the files of a deck, or of what the tool keeps: it has one card
    // more for the first, and two more for the other.
    let told = |name: &str, kept: bool| {
        let cards = if kept { [4, 5] } else { [3, 5] };
        let is_told = |files: &[usize]| cards.iter().any(|it| files == [*it, 1]);
        let said = said.borrow();
        let its = said.iter().filter(|it| it.0.as_deref() == Some(name));
        its.filter(|it| is_told(&it.2)).count()
    };
    // The watch of what the tool keeps began, of which it is told.
    let both = ["p (None) main", "spare (Some(\"p\")) spare"];
    wait_for("what both decks are", cx, |cx| {
        decks(cx) == both && both.iter().all(|it| told(it, true) > 0)
    });
    // A file changes, and the plugin is told of it, of that deck alone. On a busy computer the
    // watch of the files begins late, and then it is told once that those of both may have
    // changed: so the file changes again until it was told twice more of the one.
    let mut written = told(both[0], false);
    wait_for("what changed in one deck", cx, |cx| {
        decks(cx);
        let (its, others) = (told(both[0], false), told(both[1], false));
        if its >= written {
            written = its + 1;
            fs::write(project.join("notes/new.md"), written.to_string()).unwrap();
        }
        its >= others + 2
    });
    // An action is done with what is written, and the plugin empties that.
    let id = workspace.read_with(cx, |it, cx| it.repositories(cx).next().unwrap().id);
    cx.update(|_, cx| {
        let all = cx.global_mut::<SourceControl>();
        let actions: Vec<_> = all.message_actions(id).map(|it| it.id.clone()).collect();
        assert_eq!(actions, ["bid"]);
        all.write_message(id, "two spades");
        run_message_action(id, "bid", cx);
    });
    let written =
        |cx: &TestAppContext| cx.read(|cx| cx.global::<SourceControl>().message(id).len());
    wait_for("the bid", cx, |cx| written(cx) == 0);
    // With the plugin they go.
    cx.update(|_, cx| {
        fs::remove_dir_all(&hello).unwrap();
        xm_plugins::reload(cx);
    });
    wait_for("the decks to go", cx, |cx| decks(cx).is_empty());
}

#[gpui::test]
fn the_languages_of_the_installed_plugins_have_their_files_known(cx: &mut TestAppContext) {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("xm-plugins-languages");
    let _ = fs::remove_dir_all(&root);
    let plugins_dir = root.join("plugins");
    // The fixture, and the same plugin under another id whose language has other files.
    let (hello, other) = (plugins_dir.join("hello"), plugins_dir.join("other"));
    let fixture = common::fixture_folder();
    for folder in [&hello, &other] {
        fs::create_dir_all(folder).unwrap();
        fs::copy(fixture.join(common::WASM), folder.join(common::WASM)).unwrap();
    }
    let manifest = fs::read_to_string(fixture.join(MANIFEST_FILE)).unwrap();
    fs::write(hello.join(MANIFEST_FILE), &manifest).unwrap();
    let manifest = manifest
        .replace("id = \"xmide.hello\"", "id = \"xmide.other\"")
        .replace("id = \"greeting\"", "id = \"postcard\"")
        .replace("languages = [\"greeting\"]", "languages = [\"postcard\"]")
        .replace(
            "[\"*.greeting\"]",
            "[\"*.postcard\", \"*.holiday.greeting\"]",
        );
    fs::write(other.join(MANIFEST_FILE), manifest).unwrap();

    let language = |name: &str, cx: &mut TestAppContext| {
        let path = Path::new("/somewhere").join(name);
        cx.update(|cx| language_id(&path, cx).map(|id| id.to_string()))
    };
    // Whether breakpoints can be set in a file: its language has a plugin's debugger.
    let breakpoints = |name: &str, cx: &mut TestAppContext| {
        let path = Path::new("/somewhere").join(name);
        cx.update(|cx| breakpoints_allowed(&path, cx))
    };
    let endings = |language: &str, cx: &mut TestAppContext| {
        cx.update(|cx| cx.default_global::<LanguageIdRegistry>().endings(language))
    };
    assert_eq!(language("hi.greeting", cx), None);
    assert!(!breakpoints("hi.greeting", cx));
    start(&plugins_dir, cx);
    // Each plugin's language has its files, in either case; the closest pattern decides.
    assert_eq!(language("hi.greeting", cx).unwrap(), "greeting");
    assert_eq!(language("HI.GREETING", cx).unwrap(), "greeting");
    assert_eq!(language("rome.postcard", cx).unwrap(), "postcard");
    assert_eq!(language("easter.holiday.greeting", cx).unwrap(), "postcard");
    assert_eq!(language("notes.md", cx), None);
    assert_eq!(endings("greeting", cx), [":"]);
    assert_eq!(endings("postcard", cx), [":"]);
    assert!(breakpoints("hi.greeting", cx) && breakpoints("rome.postcard", cx));
    assert!(!breakpoints("notes.md", cx));

    // A plugin that is gone takes its languages with it; the other one is started again.
    cx.update(|cx| {
        fs::remove_dir_all(&other).unwrap();
        xm_plugins::reload(cx);
    });
    wait_for("the languages of one plugin", cx, |cx| {
        let holiday = language("easter.holiday.greeting", cx);
        holiday.as_deref() == Some("greeting")
    });
    assert_eq!(language("rome.postcard", cx), None);
    assert!(endings("postcard", cx).is_empty());
    // And its debugger: only the files the other plugin's debugger knows are left.
    assert!(breakpoints("easter.holiday.greeting", cx) && !breakpoints("rome.postcard", cx));
}

/// A plugin that is only a manifest, with a language whose grammar is the Rust one: it
/// colours what `query` says. `grammar` is the content of its grammar file.
fn grammar_plugin(folder: &Path, language: &str, ending: &str, grammar: &[u8], query: &str) {
    let name = folder.file_name().unwrap().to_str().unwrap();
    let manifest = format!(
        r#"
        id = "acme.{name}"
        name = "The {name} plugin"
        version = "1.0.0"
        api_version = "0.1"

        [[contributes.languages]]
        id = "{language}"
        patterns = ["*.{ending}"]
        grammar = "grammar.wasm"
        grammar-name = "rust"
        highlights = "highlights.scm"
        "#
    );
    fs::create_dir_all(folder).unwrap();
    fs::write(folder.join(MANIFEST_FILE), manifest).unwrap();
    fs::write(folder.join("grammar.wasm"), grammar).unwrap();
    fs::write(folder.join("highlights.scm"), query).unwrap();
}

/// Gives the only language of the plugin in `folder` an injection query.
fn with_injections(folder: &Path, query: &str) {
    let manifest = folder.join(MANIFEST_FILE);
    let text = fs::read_to_string(&manifest).unwrap();
    fs::write(&manifest, text + "injections = \"injections.scm\"\n").unwrap();
    fs::write(folder.join("injections.scm"), query).unwrap();
}

#[gpui::test]
fn pieces_of_a_file_are_coloured_with_the_grammars_of_other_plugins(cx: &mut TestAppContext) {
    const RUST: &str = "../xm_syntax/tests/fixtures/rust-grammar/rust.wasm";
    let grammar = fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join(RUST)).unwrap();
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("xm-plugins-injections");
    let _ = fs::remove_dir_all(&root);
    let (plugins_dir, project) = (root.join("plugins"), root.join("p"));
    let numbers = "(integer_literal) @number";
    // Its raw strings are in the language the macro around them is called as.
    let pieces = "(macro_invocation macro: (identifier) @injection.language
        (token_tree (raw_string_literal (string_content) @injection.content)))";
    let page = plugins_dir.join("page");
    grammar_plugin(&page, "page", "page", &grammar, "(line_comment) @comment");
    with_injections(&page, pieces);
    grammar_plugin(
        &plugins_dir.join("style"),
        "style",
        "sty",
        &grammar,
        numbers,
    );
    grammar_plugin(
        &plugins_dir.join("bad"),
        "bad",
        "bad",
        b"no grammar",
        numbers,
    );
    let wrong = plugins_dir.join("wrong");
    grammar_plugin(&wrong, "wrong", "wrong", &grammar, numbers);
    with_injections(&wrong, "(no_such_node) @injection.content");
    fs::create_dir_all(&project).unwrap();
    let page = |language: &str| format!("fn f() {{ {language}!(r\"7\"); }} // x\n");
    for (name, text) in [
        ("none.page", page("nobody")),
        ("one.page", page("sty")),
        ("bad.page", page("bad")),
        ("bad2.page", page("bad")),
        ("a.wrong", "7".into()),
    ] {
        fs::write(project.join(name), text).unwrap();
    }

    start(&plugins_dir, cx);
    let (workspace, cx) = cx.add_window_view(workspace_with_docks);
    let coloured = |cx: &mut VisualTestContext| {
        workspace.read_with(cx, |workspace, cx| {
            let view = workspace.pane().read(cx).active_view().unwrap().clone();
            let editor = view.downcast::<Editor>().unwrap().read(cx);
            let text = editor.buffer().text();
            let spans = editor.highlights().iter();
            let pieces = spans.map(|span| text[span.range.clone()].to_owned());
            pieces.collect::<Vec<_>>()
        })
    };
    let open = |name: &str, cx: &mut VisualTestContext| {
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_file(project.join(name), window, cx);
        });
        cx.run_until_parked();
        coloured(cx)
    };
    // A language nobody brings is no problem: its piece has no colours of its own.
    assert_eq!(open("none.page", cx), ["// x"]);
    assert!(notifications(cx).is_empty());
    // No file in the other language was opened: its grammar is loaded for the piece.
    assert_eq!(open("one.page", cx), ["7", "// x"]);
    // What is typed can have a piece, and the piece is no more.
    cx.simulate_input("fn g() { style!(r\"8 9\"); }\n");
    assert_eq!(coloured(cx), ["8", "9", "7", "// x"]);
    cx.simulate_input("// ");
    assert_eq!(coloured(cx), ["8", "9", "// fn f() { sty!(r\"7\"); } // x"]);

    // One that cannot be loaded is said once, and the rest of the file has its colours.
    assert!(notifications(cx).is_empty());
    assert_eq!(open("bad.page", cx), ["// x"]);
    assert_eq!(open("bad2.page", cx), ["// x"]);
    let [problem] = &notifications(cx)[..] else {
        panic!("{:?}", notifications(cx));
    };
    let expected = "Error The bad plugin: bad files are shown without colours: the grammar";
    assert!(problem.starts_with(expected), "{problem}");
    // So is an injection query that does not fit.
    assert!(open("a.wrong", cx).is_empty());
    let problems = notifications(cx);
    assert!(
        problems.len() == 2 && problems.iter().any(|it| it.contains("the injection query")),
        "{problems:?}"
    );

    // Without its plugin, the piece has no colours either.
    fs::write(project.join("two.page"), page("style")).unwrap();
    assert_eq!(open("two.page", cx), ["7", "// x"]);
    cx.update(|_, cx| {
        fs::remove_dir_all(plugins_dir.join("style")).unwrap();
        xm_plugins::reload(cx);
    });
    wait_for("the piece without colours", cx, |cx| {
        let cx = &mut VisualTestContext::from_window(cx.windows()[0], cx);
        coloured(cx) == ["// x"]
    });
}

#[gpui::test]
fn files_are_coloured_with_the_grammars_of_the_plugins(cx: &mut TestAppContext) {
    const RUST: &str = "../xm_syntax/tests/fixtures/rust-grammar/rust.wasm";
    let grammar = fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join(RUST)).unwrap();
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("xm-plugins-grammars");
    let _ = fs::remove_dir_all(&root);
    let (plugins_dir, project) = (root.join("plugins"), root.join("p"));
    let (comments, numbers) = ("(line_comment) @comment", "(integer_literal) @number");
    // Two plugins with the same language, one with another, and one whose grammar is none.
    // The first one's is not there until after it is loaded.
    let first = plugins_dir.join("a");
    grammar_plugin(&first, "oxide", "ox", b"not yet", comments);
    grammar_plugin(&plugins_dir.join("b"), "oxide", "ox", &grammar, numbers);
    grammar_plugin(&plugins_dir.join("c"), "rust", "rs", &grammar, numbers);
    grammar_plugin(
        &plugins_dir.join("d"),
        "bad",
        "bad",
        b"no grammar",
        comments,
    );
    fs::create_dir_all(&project).unwrap();
    for name in ["one.ox", "two.ox", "main.rs", "one.bad", "two.bad"] {
        fs::write(project.join(name), "const N: u8 = 7; // seven\n").unwrap();
    }

    start(&plugins_dir, cx);
    fs::write(first.join("grammar.wasm"), &grammar).unwrap();
    // No grammar was read, so nothing is wrong yet.
    assert!(notifications(cx).is_empty());

    let (workspace, cx) = cx.add_window_view(workspace_with_docks);
    // The coloured pieces of the file in the active tab.
    let coloured = |cx: &mut VisualTestContext| {
        workspace.read_with(cx, |workspace, cx| {
            let pane = workspace.pane().read(cx);
            let view = pane.active_view().unwrap().clone();
            let editor = view.downcast::<Editor>().unwrap();
            let editor = editor.read(cx);
            let text = editor.buffer().text();
            let spans = editor.highlights().iter();
            let pieces = spans.map(|span| text[span.range.clone()].to_owned());
            pieces.collect::<Vec<_>>()
        })
    };
    let open = |name: &str, cx: &mut VisualTestContext| {
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_file(project.join(name), window, cx);
        });
        let at_once = coloured(cx);
        cx.run_until_parked();
        (at_once, coloured(cx))
    };
    let code = |language: &str, cx: &mut VisualTestContext| {
        cx.update(|_, cx| highlight_code(language, "7 // x", cx).map(|spans| spans.len()))
    };
    let none = Vec::<String>::new;
    assert_eq!(code("ox", cx), None);
    // Plain until the grammar is there; the next file has it at once. The first plugin's is
    // used, as it is now and not as it was when the plugin was loaded.
    assert_eq!(open("one.ox", cx), (none(), vec!["// seven".into()]));
    assert_eq!(open("two.ox", cx).0, ["// seven"]);
    // What is typed is coloured too.
    cx.simulate_input("// ");
    assert_eq!(coloured(cx), ["// const N: u8 = 7; // seven"]);
    // And code in that language elsewhere, by its name or the ending of its files.
    assert_eq!((code("Oxide", cx), code("ox", cx)), (Some(1), Some(1)));
    // Another language has its own.
    assert_eq!(open("main.rs", cx).1, ["7"]);

    // One that cannot be loaded: said once, with whose it is.
    assert!(notifications(cx).is_empty());
    assert_eq!(open("one.bad", cx), (none(), none()));
    assert_eq!(open("two.bad", cx), (none(), none()));
    let [problem] = &notifications(cx)[..] else {
        panic!("{:?}", notifications(cx));
    };
    let expected = "Error The d plugin: bad files are shown without colours: the grammar";
    assert!(problem.starts_with(expected), "{problem}");

    // Without the plugins they had their colours from, the open files have those of the next
    // plugin with the language, or none.
    cx.update(|_, cx| {
        fs::remove_dir_all(&first).unwrap();
        fs::remove_dir_all(plugins_dir.join("c")).unwrap();
        xm_plugins::reload(cx);
    });
    open("one.ox", cx);
    wait_for("the other plugin's colours", cx, |cx| {
        let cx = &mut VisualTestContext::from_window(cx.windows()[0], cx);
        coloured(cx) == ["7"]
    });
    assert_eq!(open("main.rs", cx), (none(), none()));
}

/// The fake language server of `xm_lsp`, built once per test run.
fn fake_language_server() -> &'static Path {
    static PROGRAM: OnceLock<PathBuf> = OnceLock::new();
    PROGRAM.get_or_init(|| {
        // Into the target folder this test was built in, where most of it is built already.
        let target_dir = Path::new(env!("CARGO_TARGET_TMPDIR")).parent().unwrap();
        let cargo = env::var("CARGO").unwrap_or_else(|_| "cargo".into());
        let output = Command::new(cargo)
            .args([
                "build",
                "--locked",
                "-p",
                "xm_lsp",
                "--bin",
                "xm-lsp-fake-server",
            ])
            .arg("--target-dir")
            .arg(target_dir)
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .output()
            .expect("cargo runs");
        let errors = String::from_utf8_lossy(&output.stderr);
        assert!(
            output.status.success(),
            "building the fake server: {errors}"
        );
        let program = format!("xm-lsp-fake-server{}", env::consts::EXE_SUFFIX);
        target_dir.join("debug").join(program)
    })
}

/// Whether the process `id` is still there.
#[cfg(unix)]
fn is_running(id: u32) -> bool {
    let kill = Command::new("kill").args(["-0", &id.to_string()]).output();
    kill.expect("kill runs").status.success()
}

#[cfg(unix)]
#[gpui::test]
fn a_language_server_runs_for_each_root_with_a_file_of_its_language(cx: &mut TestAppContext) {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("xm-plugins-language-servers");
    let _ = fs::remove_dir_all(&root);
    let (plugins_dir, project) = (root.join("plugins"), root.join("p"));
    // The fixture with a language server for its cards and one that cannot be started, and
    // the same plugin under another id, whose projects have another marker.
    let (hello, other) = (plugins_dir.join("hello"), plugins_dir.join("other"));
    let fixture = common::fixture_folder();
    for folder in [&hello, &other] {
        fs::create_dir_all(folder).unwrap();
        fs::copy(fixture.join(common::WASM), folder.join(common::WASM)).unwrap();
    }
    let server = |id: &str, program: &Path| {
        format!(
            "\n[[contributes.language-servers]]\nid = \"{id}\"\nlanguages = [\"greeting\"]\n\
             projects = [\"cards\"]\nprogram = '{}'\n",
            program.display()
        )
    };
    let manifest = fs::read_to_string(fixture.join(MANIFEST_FILE)).unwrap();
    // The language's files are not the ones the fixture's own editor opens.
    let language = "id = \"greeting\"\npatterns = [\"*.greeting\"]";
    assert!(manifest.contains(language));
    let manifest = manifest
        .replace(language, "id = \"greeting\"\npatterns = [\"*.card\"]")
        .replace("entry = ", "capabilities = [\"process\"]\nentry = ")
        + &server("cards-ls", fake_language_server());
    // The one that can be started asks for its settings, and writes down the answers.
    let log = root.join("log");
    let settings = format!(
        "args = [\"--ask-settings\", \"--lenses\", '--log={}']\n\
         commands = [\"editor.foreign\"]\nexperimental = {{ told = true }}\n\
         check-again = \"workspace/checkAgain\"\n\
         settings.cards = {{ size = 3, suits = [\"cups\"] }}\n",
        log.display()
    );
    let manifest = manifest + &settings;
    let missing = root.join("no-such-server");
    let broken = server("broken", &missing) + "install = \"cargo install it\"\n";
    fs::write(hello.join(MANIFEST_FILE), manifest.clone() + &broken).unwrap();
    let manifest = manifest
        .replace("id = \"xmide.hello\"", "id = \"xmide.other\"")
        .replace("name = \"Hello\"", "name = \"Other\"")
        .replace("cards.toml", "decks.toml");
    fs::write(other.join(MANIFEST_FILE), manifest).unwrap();
    for file in [
        "one/cards.toml",
        "one/a.card",
        "one/notes.md",
        "two/cards.toml",
        "two/decks.toml",
        "two/b.card",
        "two/deep/c.card",
        "loose/d.card",
    ] {
        fs::create_dir_all(project.join(file).parent().unwrap()).unwrap();
        fs::write(project.join(file), "").unwrap();
    }

    cx.update(|cx| {
        let registry = xm_settings::SettingsRegistry::default();
        let file = Some(root.join("settings.toml"));
        xm_settings::Settings::init(registry, file, cx);
    });
    start(&plugins_dir, cx);
    let (workspace, cx) = cx.add_window_view(workspace_with_docks);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&project, window, cx).unwrap();
    });
    let open = |file: &str, cx: &mut VisualTestContext| {
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_file(project.join(file), window, cx);
        });
    };
    // The servers, as `owner/id in root: state`, once the workspace has looked again, and
    // the processes of those that run.
    let look = |cx: &mut TestAppContext| {
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        let servers = workspace.read_with(cx, |workspace, _| workspace.language_servers());
        let line = |server: &xm_workspace::RunningLanguageServer| {
            let (owner, id, root) = (&server.owner, &server.id, &server.root);
            format!("{owner}/{id} in {root}: {:?}", server.state)
        };
        let mut lines: Vec<_> = servers.iter().map(line).collect();
        lines.sort();
        let ready = |server: &&xm_workspace::RunningLanguageServer| {
            server.state == LanguageServerState::Ready
        };
        let processes: Vec<u32> = servers
            .iter()
            .filter(ready)
            .filter_map(|s| s.process)
            .collect();
        (lines, processes)
    };
    let reported = |cx: &mut TestAppContext| {
        let mut reported = notifications(cx);
        reported.retain(|line| line.contains("language server"));
        reported.sort();
        reported
    };

    // Files of no language, and of the language but in no project: no server.
    open("one/notes.md", cx);
    open("loose/d.card", cx);
    wait_for("the roots", cx, |cx| {
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        workspace.read_with(cx, |workspace, _| workspace.project_roots().len() == 3)
    });
    assert_eq!(look(cx).0, [""; 0]);

    // A file of a project: its plugin's servers, in the project's root. The other plugin
    // has no project there.
    open("one/a.card", cx);
    let one = [
        "xmide.hello/broken in one: Failed",
        "xmide.hello/cards-ls in one: Ready",
    ];
    wait_for("the server of the first root", cx, |cx| look(cx).0 == one);
    // Those of the manifest, with what the plugin gave for the root.
    let answered = |greeting: &str, cx: &mut VisualTestContext| {
        let cards = format!(r#"{{"greeting":"{greeting}","size":3,"suits":["cups"]}}"#);
        let answered = format!(r#""answered":[3,{cards},null,{{"cards":{cards}}}]"#);
        wait_for("its settings", cx, |cx| {
            look(cx);
            fs::read_to_string(&log).is_ok_and(|log| log.contains(&answered))
        });
    };
    answered("Hello", cx);
    // The server was told what the manifest has under `experimental`, and a lens of its
    // that names a command the manifest lists is given to the plugin: the fixture knows
    // no such command, and what it says is told.
    let lenses = |cx: &mut TestAppContext| {
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        let editor = workspace.read_with(cx, |workspace, cx| {
            let view = workspace.pane().read(cx).active_view().unwrap().clone();
            view.downcast::<Editor>().unwrap()
        });
        let owner = xm_editor::DecorationOwner {
            order: 0,
            name: "code-lenses".into(),
        };
        let texts = editor.read_with(cx, |editor, cx| {
            let above = editor.document().read(cx).texts_above(&owner).to_vec();
            let said = |it: xm_editor::TextAbove| (it.text.to_string(), it.action);
            above.into_iter().map(said).collect::<Vec<_>>()
        });
        (editor, owner, texts)
    };
    wait_for("the lenses", cx, |cx| lenses(cx).2.len() == 4);
    let (editor, owner, texts) = lenses(cx);
    assert_eq!(texts[3].0, r#"told {"told":true}"#);
    let action = texts[2].1.clone().expect("the lens can be clicked");
    editor.update(cx, |_, cx| {
        cx.emit(xm_editor::DecorationClicked { owner, action })
    });
    let refused = "Error Hello: xmide.hello: cards-ls has no command editor.foreign";
    wait_for("what the plugin says", cx, |cx| {
        look(cx);
        notifications(cx).iter().any(|line| line.contains(refused))
    });
    // The plugin gives others, as its own setting changed: the same process is told.
    let (_, before) = look(cx);
    cx.update(|_, cx| {
        let settings = xm_settings::Settings::global(cx).unwrap();
        let value = xm_settings::Value::Text("Hi".into());
        let key = "xmide.hello.greeting";
        let set = settings.update(cx, |it, cx| it.set(key, Some(&value), None, cx));
        set.unwrap();
    });
    answered("Hi", cx);
    assert_eq!(look(cx).1, before);
    // Another program writes a file: it is asked to check again with what the manifest says.
    fs::write(project.join("one/more.card"), "").unwrap();
    wait_for("the check", cx, |cx| {
        look(cx);
        fs::read_to_string(&log).is_ok_and(|log| log.contains("workspace/checkAgain"))
    });

    // Two files of another root, which is a project for both plugins: one server each, and
    // they all run at once.
    open("two/b.card", cx);
    open("two/deep/c.card", cx);
    let all = [
        one[0],
        "xmide.hello/broken in two: Failed",
        one[1],
        "xmide.hello/cards-ls in two: Ready",
        "xmide.other/cards-ls in two: Ready",
    ];
    wait_for("the servers of both roots", cx, |cx| look(cx).0 == all);
    let (_, processes) = look(cx);
    assert_eq!(processes.len(), 3);
    assert!(processes.iter().all(|id| is_running(*id)));
    // The server that cannot be started was reported once for each root, and is not tried
    // again.
    let problem = |root: &str| {
        let missing = missing.display();
        format!(
            "Error Hello: The language server broken in {root} was not started: {missing} is not \
             installed: there is no such file. To get it: cargo install it"
        )
    };
    assert_eq!(reported(cx), [problem("one"), problem("two")]);

    // A root that is no longer one loses its servers: here, the first plugin's.
    fs::remove_file(project.join("two/cards.toml")).unwrap();
    let fewer = [one[0], one[1], all[4]];
    wait_for("the servers of what is left", cx, |cx| look(cx).0 == fewer);
    let (_, left) = look(cx);
    let stopped: Vec<u32> = processes
        .iter()
        .copied()
        .filter(|id| !left.contains(id))
        .collect();
    assert_eq!((left.len(), stopped.len()), (2, 1));
    wait_for("the end of its process", cx, |_| !is_running(stopped[0]));

    // A plugin that is gone takes its servers with it.
    cx.update(|_, cx| {
        fs::remove_dir_all(&other).unwrap();
        xm_plugins::reload(cx);
    });
    wait_for("the servers of one plugin", cx, |cx| look(cx).0 == one);
    wait_for("the end of the other's", cx, |_| {
        left.iter().filter(|id| is_running(**id)).count() <= 1
    });

    // And the window takes the rest.
    let (_, last) = look(cx);
    assert!(is_running(last[0]));
    assert!(cx.simulate_close());
    wait_for("the end of the last one", cx, |_| !is_running(last[0]));
}

#[gpui::test]
fn a_plugin_is_given_its_settings_and_told_when_they_change(cx: &mut TestAppContext) {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("xm-plugins-settings");
    let folder = root.join("plugins/hello");
    fs::create_dir_all(&folder).unwrap();
    for file in [MANIFEST_FILE, common::WASM] {
        fs::copy(common::fixture_folder().join(file), folder.join(file)).unwrap();
    }
    let file = root.join("settings.toml");
    fs::write(&file, "xmide.hello.greeting = 'Hi'\n").unwrap();
    cx.update(|cx| {
        let registry = xm_settings::SettingsRegistry::default();
        xm_settings::Settings::init(registry, Some(file), cx);
    });
    start(&root.join("plugins"), cx);
    let told = |text: &str| format!("Info Hello: Settings changed: {text}; another's: none");
    let mut seen = Vec::new();
    wait_for("the settings of the file", cx, |cx| {
        seen = notifications(cx);
        !seen.is_empty()
    });
    assert_eq!(seen, [told("greeting = Hi / Hi")]);

    // Changed in Preferences: the plugin is told.
    cx.update(|cx| {
        let settings = xm_settings::Settings::global(cx).unwrap();
        let value = xm_settings::Value::Bool(true);
        let set = settings.update(cx, |it, cx| {
            it.set("xmide.hello.loud", Some(&value), None, cx)
        });
        set.unwrap();
    });
    wait_for("the change", cx, |cx| {
        seen = notifications(cx);
        seen.len() > 1
    });
    assert_eq!(seen[1..], [told("loud = true / true")]);
    let _ = fs::remove_dir_all(&root);
}

#[gpui::test]
fn a_plugin_writes_a_setting_in_the_file_of_the_user(cx: &mut TestAppContext) {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("xm-plugins-set-setting");
    let _ = fs::remove_dir_all(&root);
    let folder = root.join("plugins/hello");
    fs::create_dir_all(&folder).unwrap();
    for file in [MANIFEST_FILE, common::WASM] {
        fs::copy(common::fixture_folder().join(file), folder.join(file)).unwrap();
    }
    let file = root.join("settings.toml");
    let before = "# Mine\nxmide.hello.greeting = 'Hi' # short\n";
    fs::write(&file, before).unwrap();
    cx.update(|cx| {
        let registry = xm_settings::SettingsRegistry::default();
        xm_settings::Settings::init(registry, Some(file.clone()), cx);
    });
    start(&root.join("plugins"), cx);
    let is_said = |text: &'static str| {
        move |cx: &mut TestAppContext| notifications(cx).iter().any(|it| it.contains(text))
    };
    wait_for(
        "the settings of the file",
        cx,
        is_said("greeting = Hi / Hi"),
    );
    let shout = |cx: &mut TestAppContext| {
        cx.update(|cx| Plugins::run_command("xmide.hello", "shout", cx));
    };
    // It cannot be written in a file that is not TOML, which is told once of each setting:
    // together or not, as the events come from the thread of the plugin.
    fs::write(&file, "not = = toml").unwrap();
    let count = |texts: [&str; 2], cx: &mut TestAppContext| {
        let all = notifications(cx);
        let has = |it: &&String| texts.iter().all(|text| it.contains(text));
        all.iter().filter(has).count()
    };
    shout(cx);
    shout(cx);
    // The last thing that each says, once all is set.
    wait_for("both to end", cx, |cx| count(["greeting: Ok", ""], cx) == 4);
    for name in ["xmide.hello.greeting", "xmide.hello.loud"] {
        let failed = [name, "could not be written in the settings"];
        assert_eq!(count(failed, cx), 1, "{:?}", notifications(cx));
    }
    assert_eq!(count(["must be true or false", ""], cx), 2);
    assert_eq!(fs::read_to_string(&file).unwrap(), "not = = toml");

    // The last value of each. It is told of both, together or not.
    fs::write(&file, before).unwrap();
    shout(cx);
    for change in ["greeting = Two / Two", "loud = true / true"] {
        wait_for("the change", cx, is_said(change));
    }
    let text = fs::read_to_string(&file).unwrap();
    assert!(
        text.starts_with("# Mine\nxmide.hello.greeting = \"Two\" # short\n"),
        "{text}"
    );
    let loud = |cx: &mut TestAppContext| {
        cx.update(|cx| {
            let settings = xm_settings::Settings::global(cx).unwrap();
            settings.read(cx).get::<bool>("xmide.hello.loud", None)
        })
    };
    assert_eq!(loud(cx), Some(true));
    let _ = fs::remove_dir_all(&root);
}

#[gpui::test]
fn a_setting_written_in_activate_is_kept_and_one_of_the_ide_is_never_written(
    cx: &mut TestAppContext,
) {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("xm-plugins-early-setting");
    let _ = fs::remove_dir_all(&root);
    let manifest = fs::read_to_string(common::fixture_folder().join(MANIFEST_FILE)).unwrap();
    let manifest = manifest.replace("default = \"Hello\"", "default = \"SHOUT\"");
    // The second has the name of a setting that is there, as one of the IDE.
    for id in ["xmide.hello", "acme.taken"] {
        let folder = root.join("plugins").join(id);
        fs::create_dir_all(&folder).unwrap();
        let manifest = manifest.replacen("id = \"xmide.hello\"", &format!("id = \"{id}\""), 1);
        fs::write(folder.join(MANIFEST_FILE), manifest).unwrap();
        fs::copy(
            common::fixture_folder().join(common::WASM),
            folder.join(common::WASM),
        )
        .unwrap();
    }
    let file = root.join("settings.toml");
    cx.update(|cx| {
        let mut registry = xm_settings::SettingsRegistry::default();
        let taken = xm_settings::Setting {
            key: "acme.taken.loud".into(),
            kind: xm_settings::Kind::Bool,
            default: xm_settings::Value::Bool(false),
            description: "Of the IDE.".into(),
            per_language: false,
        };
        registry.register(taken).unwrap();
        xm_settings::Settings::init(registry, Some(file.clone()), cx);
    });
    start(&root.join("plugins"), cx);
    let is_ready = |cx: &mut TestAppContext| cx.update(|cx| cx.global::<Plugins>().is_ready());
    wait_for("the plugins", cx, is_ready);
    wait_for("the file", cx, |_| file.exists());
    cx.run_until_parked();
    let text = fs::read_to_string(&file).unwrap();
    assert_eq!(text, "[xmide.hello]\nloud = true\n");
    let _ = fs::remove_dir_all(&root);
}
