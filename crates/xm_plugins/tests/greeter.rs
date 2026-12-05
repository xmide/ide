//! The fixture plugin's greeter view, end to end: the real component on the plugin thread,
//! its side panel in a window.

use std::{
    fs,
    path::Path,
    thread,
    time::{Duration, Instant},
};

use gpui::{
    AnyView, Context, Modifiers, Render, TestAppContext, VisualTestContext, WeakEntity, Window,
    div, prelude::*,
};
use xm_actions::{ActionRegistry, Keymap};
use xm_plugin_api::MANIFEST_FILE;
use xm_plugins::{PluginViewPanel, Plugins};
use xm_ui_tree::NodeKind;
use xm_workspace::SidePanelRegistry;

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

#[gpui::test]
fn the_greeter_panel_shows_the_plugins_tree_and_greets(cx: &mut TestAppContext) {
    let plugins_dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("xm-plugins-greeter");
    let folder = plugins_dir.join("hello");
    fs::create_dir_all(&folder).unwrap();
    for file in [MANIFEST_FILE, common::WASM] {
        fs::copy(common::fixture_folder().join(file), folder.join(file)).unwrap();
    }

    cx.update(|cx| {
        xm_theme::init(cx);
        let mut registry = ActionRegistry::new();
        xm_editor::register_actions(&mut registry).unwrap();
        let keymap = xm_editor::bind_default_keys(Keymap::new());
        keymap.install(&registry, cx).unwrap();
        cx.set_global(registry);
        cx.set_global(keymap);
        xm_plugins::init_in(Some(plugins_dir), cx);
    });
    wait_for("the plugins", cx, |cx| {
        cx.update(|cx| cx.global::<Plugins>().is_ready())
    });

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
