//! A plugin that suggests what to write (the fixture), end to end: the real component on the
//! plugin thread, and a user who types in a workspace's editor.

use std::{
    fs,
    path::Path,
    thread,
    time::{Duration, Instant},
};

use gpui::{Entity, TestAppContext, VisualTestContext};
use xm_actions::{ActionRegistry, Keymap};
use xm_editor::Editor;
use xm_plugins::Plugins;
use xm_workspace::Workspace;

#[path = "../../xm_plugin_host/tests/common/mod.rs"]
mod common;

/// Lets the plugin thread work until `done`. It is a real thread, so this waits for it.
fn wait_for(
    what: &str,
    cx: &mut TestAppContext,
    mut done: impl FnMut(&mut TestAppContext) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
        cx.executor().advance_clock(Duration::from_millis(300));
        cx.run_until_parked();
        if done(cx) {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        thread::sleep(Duration::from_millis(10));
    }
}

fn text_and_suggestion(
    editor: &Entity<Editor>,
    cx: &mut TestAppContext,
) -> (String, Option<String>) {
    editor.read_with(cx, |editor, cx| {
        let text = editor.document().read(cx).buffer().text();
        (text, editor.suggested_text().map(str::to_owned))
    })
}

#[gpui::test]
fn what_a_plugin_suggests_is_shown_while_typing_and_tab_accepts_it(cx: &mut TestAppContext) {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("xm-plugins-suggestions");
    let _ = fs::remove_dir_all(&root);
    let (plugins_dir, project) = (root.join("plugins"), root.join("project"));
    fs::create_dir_all(&plugins_dir).unwrap();
    fs::create_dir_all(&project).unwrap();
    let plugin = common::suggesting_folder("xm-plugins-suggesting");
    fs::rename(plugin, plugins_dir.join("hello")).unwrap();
    let card = project.join("wishes.greeting");
    fs::write(&card, "\nYours\n").unwrap();

    cx.update(|cx| {
        xm_theme::init(cx);
        let mut registry = ActionRegistry::new();
        xm_editor::register_actions(&mut registry).unwrap();
        xm_plugins::register_actions(&mut registry).unwrap();
        let keymap = xm_editor::bind_default_keys(Keymap::new());
        keymap.install(&registry, cx).unwrap();
        cx.set_global(registry);
        cx.set_global(keymap);
        xm_plugins::init_in(Some(plugins_dir), cx);
    });
    wait_for("the plugin", cx, |cx| {
        cx.update(|cx| cx.global::<Plugins>().active().len() == 1)
    });
    // The card is its text here, not the plugin's editor for it.
    cx.update(|cx| {
        let editors = cx.default_global::<xm_workspace::CustomEditorRegistry>();
        editors.unregister("xmide.hello.greeting-card");
    });

    let (workspace, cx) = cx.add_window_view(Workspace::new);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&project, window, cx).unwrap();
        workspace.open_file(&card, window, cx);
    });
    cx.run_until_parked();
    let editor = workspace.read_with(cx, |workspace, cx| {
        let view = workspace.pane().read(cx).active_view().cloned();
        view.and_then(|view| view.downcast::<Editor>().ok())
            .expect("the file is open as text")
    });

    // It gives the line again from its start: what is new of it is shown.
    cx.simulate_input("Dear");
    let expect = |text: &str, suggested: Option<&str>, cx: &mut VisualTestContext| {
        let expected = (text.to_owned(), suggested.map(str::to_owned));
        wait_for("the suggestion", cx, |cx| {
            text_and_suggestion(&editor, cx) == expected
        });
    };
    let rest = " friend,\nhow are you?";
    expect("Dear\nYours\n", Some(rest), cx);
    cx.simulate_keystrokes("tab");
    let whole = format!("Dear{rest}\nYours\n");
    expect(&whole, None, cx);

    // Loaded again, what it suggested is gone.
    cx.simulate_keystrokes("cmd-z");
    cx.simulate_input(" ");
    expect("Dear \nYours\n", Some(&rest[1..]), cx);
    cx.update(|_, cx| xm_plugins::reload(cx));
    expect("Dear \nYours\n", None, cx);
}
