//! The fixture plugin's greeter view and its greeting-card editor, end to end: the real
//! component on the plugin thread, its panels in a window.

use std::{
    fs,
    path::Path,
    rc::Rc,
    thread,
    time::{Duration, Instant},
};

use gpui::{
    AnyView, Context, Entity, Modifiers, Render, TestAppContext, VisualTestContext, WeakEntity,
    Window, div, prelude::*,
};
use xm_actions::{ActionRegistry, Keymap};
use xm_plugin_api::MANIFEST_FILE;
use xm_plugins::{PluginViewPanel, Plugins};
use xm_ui_tree::NodeKind;
use xm_workspace::{
    BuildEditorView, BuildPanelView, CustomEditorRegistry, Notification, NotificationCenter,
    SidePanelRegistry,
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

    // The fixture is copied into the plugins folder under its id, and started.
    let source = common::fixture_folder().to_owned();
    cx.update(|cx| xm_plugins::install_from_folder(source.clone(), cx))
        .detach();
    wait_for("the plugin", cx, |cx| greeter_panel(cx).is_some());
    let installed = plugins_dir.join("xmide.hello");
    assert!(installed.join(MANIFEST_FILE).is_file() && installed.join(common::WASM).is_file());
    cx.update(|cx| {
        let active = cx.global::<Plugins>().active();
        assert_eq!(active.len(), 1);
        assert_eq!(active[0].folder, installed);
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
}

/// How a tab of the editor that `*.greeting` files open in is built, once a plugin has
/// contributed one.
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
