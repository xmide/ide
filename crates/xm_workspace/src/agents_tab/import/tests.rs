use std::fs;
use std::path::Path;

use gpui::{
    Entity, Keystroke, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, TestAppContext,
    VisualTestContext, point, size,
};
use xm_project::{AgentOptions, KeptOwnAgents, OwnAgent};

use super::super::tests::{chosen, click, open, refused, write};
use super::*;
use crate::agent_launch::Part;
use crate::agents::tests::{agent, machine, remove_machine, wait_for_the_look, write_program};

/// Shows a file with `agents`, as the user does who chooses it.
fn show(tab: &Entity<AgentsTab>, folder: &Path, agents: &str, cx: &mut VisualTestContext) {
    let file = folder.join("acp.json");
    fs::write(&file, format!(r#"{{"agent_servers": {agents}}}"#)).unwrap();
    show_as_it_is(tab, &file, cx);
}

fn show_as_it_is(tab: &Entity<AgentsTab>, file: &Path, cx: &mut VisualTestContext) {
    let file = file.to_path_buf();
    tab.update_in(cx, |tab, window, cx| tab.show_file(file, window, cx));
    cx.run_until_parked();
    cx.executor().advance_clock(NOT_YET);
}

fn names(tab: &Entity<AgentsTab>, cx: &mut VisualTestContext) -> Vec<String> {
    tab.read_with(cx, |tab, cx| {
        let agents = tab.agents.read(cx).agents();
        agents.map(|it| it.name.to_string()).collect()
    })
}

/// Whether the page is there: what was drawn once has bounds for ever.
fn is_shown(tab: &Entity<AgentsTab>, cx: &mut VisualTestContext) -> bool {
    tab.read_with(cx, |tab, _| tab.import.is_some())
}

#[gpui::test]
fn agents_of_a_file_are_shown_and_only_those_the_user_takes_are_kept(cx: &mut TestAppContext) {
    let folder = machine("tab-import");
    // Whatever starts it leaves a file.
    write_program(&folder.join("mine"), "echo \"$@\" > \"$0.run\"; echo 1.0.0");
    let (tab, cx) = open(&folder, vec![agent("acme", "one")], cx);
    let agents = tab.read_with(cx, |tab, _| tab.agents.clone());
    show(
        &tab,
        &folder,
        r#"{
            "One": {"command": "mine", "args": ["acp"], "env": {"API_KEY": "hush", "LOG": "1"}},
            "Two": {"command": "mine"},
            "Wrong": {"args": []}
        }"#,
        cx,
    );
    for shown in ["agents-import-0", "agents-import-1"] {
        assert!(cx.debug_bounds(shown).is_some(), "{shown}");
    }
    assert!(cx.debug_bounds("agents-import-2").is_none());
    let kept = KeptOwnAgents::new(&folder.join("sessions"));
    assert_eq!(kept.all(), []);

    click("agents-import-0", cx);
    wait_for_the_look(&agents, cx);
    assert_eq!(names(&tab, cx), ["one", "One 2"]);
    assert!(is_drawn("agents-import-0-done", cx));
    assert!(is_drawn("agents-import-0-done-name", cx));
    // Taken once more it is not another.
    tab.update(cx, |tab, cx| tab.take_one(0, cx));
    assert_eq!(names(&tab, cx).len(), 2);
    let (id, its) = kept.all().remove(0);
    let its = its.unwrap();
    assert_eq!(its.options.args, Some(vec!["acp".into()]));
    assert_eq!(its.options.env, Some([("LOG".into(), "1".into())].into()));
    let file = fs::read_dir(folder.join("sessions/own-agents")).unwrap();
    for file in file {
        let text = fs::read_to_string(file.unwrap().path()).unwrap();
        assert!(!text.contains("hush"), "{text}");
    }
    // It was found, and not even asked for its version.
    let found = agents.read_with(cx, |it, _| {
        let key = it.agents().nth(1).unwrap().key.clone();
        it.installed(&key).unwrap().command.path().is_some()
    });
    assert!(found && !folder.join("mine.run").exists());

    // The user goes to it from there.
    click("agents-import-close", cx);
    assert_eq!(chosen(&tab, cx), id);
    assert!(cx.debug_bounds("agent-field-Command").is_some());
    remove_machine(&folder);
}

#[gpui::test]
fn the_file_is_the_one_the_user_chooses(cx: &mut TestAppContext) {
    let folder = machine("tab-import-file");
    let (tab, cx) = open(&folder, vec![agent("acme", "one")], cx);
    // What was typed is taken before, or the user is told why not. The dialog would panic here.
    write("agent-field-Env", "MY_TOKEN=hush", cx);
    click("agents-import", cx);
    assert!(refused(&tab, Part::Env, cx).contains("keychain"));
    // Nothing is looked for or read before the user chose it.
    assert!(!is_shown(&tab, cx));
    let file = folder.join("chosen.json");
    fs::write(&file, "{ \"hush\"").unwrap();
    show_as_it_is(&tab, &file, cx);
    assert!(cx.debug_bounds("agents-import-problem").is_some());
    // The agent that was chosen already is chosen in the list.
    click("agents-row-acme-one", cx);
    assert!(!is_shown(&tab, cx));
    assert!(cx.debug_bounds("agent-field-Command").is_some());
    remove_machine(&folder);
}

/// Whether there is a text in the part of the page with this name.
fn is_drawn(name: &str, cx: &mut VisualTestContext) -> bool {
    let name: &'static str = name.to_owned().leak();
    let bounds = cx.debug_bounds(name);
    bounds.is_some_and(|it| it.size.height > px(8.0) && it.size.width > px(8.0))
}

#[gpui::test]
fn all_there_is_to_know_of_an_agent_is_drawn(cx: &mut TestAppContext) {
    let folder = machine("tab-import-drawn");
    let (tab, cx) = open(&folder, vec![agent("acme", "one")], cx);
    let file = folder.join("acp.json");
    let text = r#"{
        "default_mcp_settings": {},
        "agent_servers": {
            "Mine": {
                "command": "a", "args": ["С", "b\u202e", "אב"], "mode": 1,
                "env": {"LOG": "1", "API_KEY": "hush"}
            },
            "Plain": {"command": "a"},
            "Wrong": {}
        }
    }"#;
    fs::write(&file, text).unwrap();
    show_as_it_is(&tab, &file, cx);
    for shown in [
        "file",
        "head-unknown",
        "head-unknown-names",
        "0-name",
        "0-line-0",
        "0-line-1",
        "0-line-2",
        "0-line-3",
        "0-variables",
        "0-variables-names",
        "0-secrets",
        "0-secrets-names",
        "0-unknown",
        "0-unknown-names",
        "0-signs",
        "0-signs-names",
        "0-letters",
        "0-letters-names",
        "0-turned",
        "1-name",
        "1-line-0",
        "2-name",
        "2-refused",
    ] {
        assert!(is_drawn(&format!("agents-import-{shown}"), cx), "{shown}");
    }
    for not in [
        "1-line-1",
        "1-variables",
        "1-secrets",
        "1-signs",
        "1-letters",
    ] {
        assert!(!is_drawn(&format!("agents-import-{not}"), cx), "{not}");
    }

    // It cannot be written.
    fs::create_dir_all(folder.join("sessions")).unwrap();
    fs::write(folder.join("sessions/own-agents"), "").unwrap();
    click("agents-import-1", cx);
    assert!(is_drawn("agents-import-1-not-done", cx));
    assert!(not_done(&tab, cx).starts_with("Not imported"));
    assert_eq!(names(&tab, cx), ["one"]);
    fs::remove_file(folder.join("sessions/own-agents")).unwrap();
    click("agents-import-1", cx);
    let agents = tab.read_with(cx, |tab, _| tab.agents.clone());
    wait_for_the_look(&agents, cx);
    assert_eq!(names(&tab, cx), ["one", "Plain"]);
    assert!(tab.read_with(cx, |tab, _| tab.import.as_ref().unwrap().not_done.is_none()));
    remove_machine(&folder);
}

#[gpui::test]
fn a_click_that_was_for_something_else_takes_no_agent(cx: &mut TestAppContext) {
    let folder = machine("tab-import-clicks");
    let (tab, cx) = open(&folder, vec![agent("acme", "one")], cx);
    show(&tab, &folder, r#"{"Two": {"command": "mine"}}"#, cx);
    let press = |name: &'static str, count: usize, first: bool, cx: &mut VisualTestContext| {
        let position = cx.debug_bounds(name).unwrap().center();
        cx.simulate_event(MouseDownEvent {
            button: MouseButton::Left,
            position,
            modifiers: Modifiers::default(),
            click_count: count,
            first_mouse: first,
        });
        cx.simulate_event(MouseUpEvent {
            button: MouseButton::Left,
            position,
            modifiers: Modifiers::default(),
            click_count: count,
        });
        cx.run_until_parked();
    };
    press("agents-import-0", 2, false, cx);
    press("agents-import-0", 1, true, cx);
    assert_eq!(names(&tab, cx), ["one"]);
    // The dialog would panic here.
    press("agents-import", 2, false, cx);
    press("agents-import", 1, true, cx);

    // Those of another file came just now.
    let file = folder.join("acp.json");
    tab.update_in(cx, |tab, window, cx| tab.show_file(file, window, cx));
    cx.run_until_parked();
    press("agents-import-0", 1, false, cx);
    assert_eq!(names(&tab, cx), ["one"]);
    cx.executor().advance_clock(NOT_YET);
    press("agents-import-0", 1, false, cx);
    assert_eq!(names(&tab, cx), ["one", "Two"]);
    press("agents-import-0-undo", 2, false, cx);
    press("agents-import-0-undo", 1, true, cx);
    assert_eq!(names(&tab, cx), ["one", "Two"]);
    press("agents-import-0-undo", 1, false, cx);
    assert_eq!(names(&tab, cx), ["one"]);
    remove_machine(&folder);
}

#[gpui::test]
fn another_file_is_seen_from_its_start(cx: &mut TestAppContext) {
    let folder = machine("tab-import-scroll");
    let (tab, cx) = open(&folder, vec![agent("acme", "one")], cx);
    cx.simulate_resize(size(px(1000.0), px(500.0)));
    let args = vec![r#""--say""#; MOST_LINES].join(",");
    let long = format!(r#"{{"Two": {{"command": "a", "args": [{args}]}}}}"#);
    show(&tab, &folder, &long, cx);
    let top = |cx: &mut VisualTestContext| cx.debug_bounds("agents-import-file").unwrap().top();
    let start = top(cx);
    let position = cx.debug_bounds("agents-import-file").unwrap().center();
    cx.simulate_event(gpui::ScrollWheelEvent {
        position,
        delta: gpui::ScrollDelta::Pixels(point(px(0.0), px(-300.0))),
        ..Default::default()
    });
    cx.run_until_parked();
    assert!(top(cx) < start - px(200.0));
    show(&tab, &folder, &long, cx);
    assert_eq!(top(cx), start);
    remove_machine(&folder);
}

/// More than there is room for.
const MOST_LINES: usize = 90;

#[gpui::test]
fn what_was_typed_while_the_dialog_was_open_is_not_lost(cx: &mut TestAppContext) {
    let folder = machine("tab-import-typed");
    let (tab, cx) = open(&folder, vec![agent("acme", "one")], cx);
    write("agent-field-Env", "MY_TOKEN=hush", cx);
    show(&tab, &folder, r#"{"Two": {"command": "a"}}"#, cx);
    assert!(!is_shown(&tab, cx));
    assert!(refused(&tab, Part::Env, cx).contains("keychain"));
    // The user leaves it all the same: they are not told once more after the dialog.
    assert!(tab.update(cx, |tab, cx| tab.may_ask(cx)));
    cx.run_until_parked();
    // If they cancel the dialog, what they typed is there, and why it was refused.
    assert!(refused(&tab, Part::Env, cx).contains("keychain"));
    let typed = tab.read_with(cx, |tab, cx| {
        tab.fields[&Part::Env].editor.read(cx).buffer().text()
    });
    assert_eq!(typed, "MY_TOKEN=hush");
    show(&tab, &folder, r#"{"Two": {"command": "a"}}"#, cx);
    assert!(is_shown(&tab, cx));

    click("agents-row-acme-one", cx);
    write("agent-field-Env", "LOG=1", cx);
    show(&tab, &folder, r#"{"Two": {"command": "a"}}"#, cx);
    assert!(is_shown(&tab, cx));
    let env = tab.read_with(cx, |tab, cx| {
        let key = tab.chosen.as_ref().unwrap();
        let options = tab.agents.read(cx).options(key).unwrap();
        options.as_ref().unwrap().env.clone()
    });
    assert_eq!(env, Some([("LOG".into(), "1".into())].into()));
    remove_machine(&folder);
}

fn marked(tab: &Entity<AgentsTab>, cx: &mut VisualTestContext) -> Option<usize> {
    tab.read_with(cx, |tab, _| tab.import.as_ref().unwrap().marked)
}

/// Why what was asked for was not done.
fn not_done(tab: &Entity<AgentsTab>, cx: &mut VisualTestContext) -> String {
    tab.read_with(cx, |tab, cx| {
        let import = tab.import.as_ref().unwrap();
        let mut told = (0..3).filter_map(|at| import.not_done(at, tab.agents.read(cx)));
        told.next().unwrap_or_default().to_owned()
    })
}

/// Presses the keys, and has the user look at what each did.
fn press(keys: &str, cx: &mut VisualTestContext) {
    for key in keys.split(' ') {
        cx.simulate_keystrokes(key);
        cx.run_until_parked();
        cx.executor().advance_clock(NOT_YET);
    }
}

/// The key goes on being pressed.
fn hold(key: &str, cx: &mut VisualTestContext) {
    cx.simulate_event(KeyDownEvent {
        keystroke: Keystroke::parse(key).unwrap(),
        is_held: true,
    });
    cx.run_until_parked();
}

#[gpui::test]
fn the_keyboard_takes_only_what_is_marked(cx: &mut TestAppContext) {
    let folder = machine("tab-import-keys");
    let (tab, cx) = open(&folder, vec![agent("acme", "one")], cx);
    let agents = tab.read_with(cx, |tab, _| tab.agents.clone());
    let all = r#"{"Two": {"command": "a"}, "Wrong": {}, "Three": {"command": "c"}}"#;
    let count = |cx: &mut VisualTestContext| names(&tab, cx).len();
    fs::write(
        folder.join("acp.json"),
        format!(r#"{{"agent_servers": {all}}}"#),
    )
    .unwrap();
    let file = folder.join("acp.json");
    tab.update_in(cx, |tab, window, cx| tab.show_file(file, window, cx));
    cx.run_until_parked();
    // The agents came just now.
    cx.simulate_keystrokes("down enter");
    assert_eq!((marked(&tab, cx), count(cx)), (None, 1));
    cx.executor().advance_clock(NOT_YET);
    // The Enter that chose the file.
    press("enter", cx);
    hold("enter", cx);
    press("up", cx);
    assert_eq!((marked(&tab, cx), count(cx)), (None, 1));

    press("down", cx);
    assert_eq!(marked(&tab, cx), Some(0));
    hold("enter", cx);
    press("cmd-enter", cx);
    assert_eq!(count(cx), 1);
    press("enter", cx);
    wait_for_the_look(&agents, cx);
    assert_eq!(names(&tab, cx), ["one", "Two"]);
    // Once more it is not another.
    press("enter", cx);
    assert_eq!(count(cx), 2);
    hold("backspace", cx);
    assert_eq!(count(cx), 2);
    press("backspace", cx);
    assert_eq!(names(&tab, cx), ["one"]);
    press("enter", cx);
    wait_for_the_look(&agents, cx);

    // Back from another tab the search has the keyboard, and an arrow goes to the page.
    let workspace = tab.read_with(cx, |tab, _| tab.workspace.upgrade().unwrap());
    workspace.update_in(cx, |it, window, cx| it.open_untitled_tab(window, cx));
    cx.run_until_parked();
    cx.dispatch_action(crate::OpenAgents);
    cx.run_until_parked();
    press("up backspace", cx);
    assert!(is_shown(&tab, cx));
    assert_eq!((marked(&tab, cx), count(cx)), (Some(0), 1));
    press("enter", cx);
    wait_for_the_look(&agents, cx);

    // One that is refused cannot be taken. The last one stays marked.
    press("down enter", cx);
    assert_eq!((marked(&tab, cx), count(cx)), (Some(1), 2));
    press("backspace", cx);
    assert_eq!(count(cx), 2);
    press("down down down", cx);
    assert_eq!(marked(&tab, cx), Some(2));
    press("up up", cx);
    assert_eq!(marked(&tab, cx), Some(0));

    // Back to the search, and to the one that was taken.
    press("escape", cx);
    assert!(!is_shown(&tab, cx));
    let name = tab.read_with(cx, |tab, cx| {
        let agent = tab.agents.read(cx).agent(tab.chosen.as_ref().unwrap());
        agent.unwrap().name.clone()
    });
    assert_eq!(name, "Two");
    let searched = |cx: &mut VisualTestContext| {
        cx.simulate_input("x");
        tab.read_with(cx, |tab, cx| tab.query.read(cx).buffer().text())
    };
    assert_eq!(searched(cx), "x");
    // So it is when another agent is chosen with the mouse.
    show(&tab, &folder, all, cx);
    press("backspace", cx);
    assert_eq!(count(cx), 2);
    press("escape", cx);
    press("backspace", cx);
    show(&tab, &folder, all, cx);
    click("agents-row-acme-one", cx);
    assert_eq!(searched(cx), "x");
    // Back from another tab Escape closes the page from the search, as the page says.
    show(&tab, &folder, all, cx);
    cx.executor().advance_clock(NOT_YET);
    workspace.update_in(cx, |it, window, cx| it.open_untitled_tab(window, cx));
    cx.run_until_parked();
    cx.dispatch_action(crate::OpenAgents);
    cx.run_until_parked();
    assert!(is_shown(&tab, cx));
    press("escape", cx);
    assert!(!is_shown(&tab, cx));
    remove_machine(&folder);
}

#[gpui::test]
fn enter_takes_an_agent_once_its_end_is_in_the_page(cx: &mut TestAppContext) {
    let folder = machine("tab-import-end");
    let (tab, cx) = open(&folder, vec![agent("acme", "one")], cx);
    let agents = tab.read_with(cx, |tab, _| tab.agents.clone());
    // Narrow and low.
    cx.simulate_resize(size(px(420.0), px(760.0)));
    let long = vec![r#""--say""#; MOST_LINES].join(",");
    let all = format!(
        r#"{{"Two": {{"command": "a"}}, "Long": {{"command": "b", "args": [{long}]}},
            "Three": {{"command": "c", "args": [{long}]}}}}"#
    );
    show(&tab, &folder, &all, cx);
    press("down down", cx);
    let page = cx.debug_bounds("agents-import-page").unwrap();
    let top = cx.debug_bounds("agents-import-1-block").unwrap().top();
    assert!((top - page.top()).abs() < px(20.0), "{top:?} {page:?}");
    // Pressed again before what came into the page was read.
    cx.simulate_keystrokes(&["enter"; 30].join(" "));
    cx.run_until_parked();
    assert_eq!(names(&tab, cx).len(), 1);
    press("up down", cx);
    let mut pressed = 0;
    while names(&tab, cx).len() == 1 {
        let button = cx.debug_bounds("agents-import-1").unwrap();
        let is_seen = button.bottom() <= page.bottom();
        press("enter", cx);
        assert_eq!(names(&tab, cx).len() == 2, is_seen);
        pressed += 1;
        assert!(pressed < 40);
    }
    assert!(pressed > 2, "{pressed}");
    wait_for_the_look(&agents, cx);

    // The user scrolled past the marked one: it comes back before anything is done with it.
    let to_the_end = |cx: &mut VisualTestContext| {
        tab.update(cx, |tab, cx| {
            let scroll = &tab.import.as_ref().unwrap().scroll;
            let most = scroll.max_offset().height;
            scroll.set_offset(point(px(0.0), -most));
            cx.notify();
        });
        cx.run_until_parked();
    };
    to_the_end(cx);
    press("backspace", cx);
    assert_eq!(names(&tab, cx).len(), 2);
    let top = cx.debug_bounds("agents-import-1-block").unwrap().top();
    assert!((top - page.top()).abs() < px(20.0));
    // Nor is a click for what a key has just brought there.
    press("down", cx);
    to_the_end(cx);
    let button = cx.debug_bounds("agents-import-2").unwrap().center();
    tab.update(cx, |tab, cx| {
        let now = cx.background_executor().now();
        tab.import.as_mut().unwrap().moved = Some(now);
    });
    cx.simulate_click(button, Modifiers::default());
    cx.run_until_parked();
    assert_eq!(names(&tab, cx).len(), 2);
    cx.executor().advance_clock(NOT_YET);
    cx.simulate_click(button, Modifiers::default());
    cx.run_until_parked();
    assert_eq!(names(&tab, cx).len(), 3);
    wait_for_the_look(&agents, cx);
    // Up from the first one are the words over all of them.
    press("up up up", cx);
    let offset = tab.read_with(cx, |tab, _| tab.import.as_ref().unwrap().scroll.offset());
    assert_eq!(offset.y, px(0.0));
    remove_machine(&folder);
}

#[gpui::test]
fn an_import_is_undone_if_nobody_changed_the_agent(cx: &mut TestAppContext) {
    let folder = machine("tab-import-undo");
    let (tab, cx) = open(&folder, vec![agent("acme", "one")], cx);
    let agents = tab.read_with(cx, |tab, _| tab.agents.clone());
    let kept = KeptOwnAgents::new(&folder.join("sessions"));
    // The same as the one in the file, from before.
    let before = OwnAgent {
        name: "Two".into(),
        options: AgentOptions {
            command: Some("a".into()),
            ..AgentOptions::default()
        },
        ..OwnAgent::default()
    };
    agents.update(cx, |it, cx| it.add_own(before, cx)).unwrap();
    let all = r#"{"Two": {"command": "a"}, "Three": {"command": "c"}}"#;
    show(&tab, &folder, all, cx);
    click("agents-import-0", cx);
    click("agents-import-1", cx);
    wait_for_the_look(&agents, cx);
    assert_eq!(names(&tab, cx), ["one", "Two", "Two 2", "Three"]);
    assert!(is_drawn("agents-import-0-undo-what", cx));
    // Each is undone by itself, and the one from before stays.
    click("agents-import-0-undo", cx);
    assert_eq!(names(&tab, cx), ["one", "Two", "Three"]);
    assert_eq!(kept.all().len(), 2);
    // Once more there is nothing to undo, and nothing is said.
    tab.update(cx, |tab, cx| tab.undo_one(0, cx));
    cx.run_until_parked();
    assert!(tab.read_with(cx, |tab, _| tab.import.as_ref().unwrap().not_done.is_none()));
    // It can be taken again.
    click("agents-import-0", cx);
    wait_for_the_look(&agents, cx);
    assert_eq!(names(&tab, cx), ["one", "Two", "Three", "Two 2"]);

    // Changed by another copy of the IDE, which this one does not know.
    let (id, its) = kept.all().remove(2);
    let mut changed = its.unwrap();
    assert_eq!(changed.name, "Two 2");
    changed.options.args = Some(vec!["--mine".into()]);
    kept.write(&id, &changed).unwrap();
    click("agents-import-0-undo", cx);
    assert!(not_done(&tab, cx).contains("changed since"));
    assert!(is_drawn("agents-import-0-not-done", cx));
    assert_eq!(kept.read(&id), Ok(changed));
    // Renamed in another window.
    let three = tab.read_with(cx, |tab, _| {
        tab.import.as_ref().unwrap().taken[&1].0.clone()
    });
    let renamed = agents.update(cx, |it, cx| it.rename(&three, "Mine", cx));
    renamed.unwrap();
    cx.run_until_parked();
    click("agents-import-1-undo", cx);
    assert!(not_done(&tab, cx).contains("changed since"));
    assert_eq!(names(&tab, cx), ["one", "Two", "Mine", "Two 2"]);

    // Removed elsewhere, it is as if it had not been imported.
    let removed = agents.update(cx, |it, cx| it.remove_own(&three, cx));
    removed.unwrap();
    cx.run_until_parked();
    assert_eq!(not_done(&tab, cx), "");
    tab.update(cx, |tab, cx| tab.undo_one(1, cx));
    cx.run_until_parked();
    assert_eq!(not_done(&tab, cx), "");
    click("agents-import-1", cx);
    wait_for_the_look(&agents, cx);
    assert_eq!(names(&tab, cx), ["one", "Two", "Two 2", "Three"]);

    // What was imported before another look at the file is not undone from there.
    show(&tab, &folder, all, cx);
    press("down backspace", cx);
    assert_eq!(names(&tab, cx).len(), 4);
    remove_machine(&folder);
}

#[gpui::test]
fn an_agent_with_a_chat_is_not_undone(cx: &mut TestAppContext) {
    let folder = machine("tab-import-chat");
    let (tab, cx) = open(&folder, vec![agent("acme", "one")], cx);
    let agents = tab.read_with(cx, |tab, _| tab.agents.clone());
    show(&tab, &folder, r#"{"Two": {"command": "a"}}"#, cx);
    click("agents-import-0", cx);
    wait_for_the_look(&agents, cx);
    let key = tab.read_with(cx, |tab, _| tab.chosen.clone().unwrap());
    let project = folder.join("project");
    fs::create_dir_all(&project).unwrap();
    let this = tab.read_with(cx, |tab, _| tab.workspace.upgrade().unwrap());
    let other = cx.update(|_, cx| {
        let options = gpui::WindowOptions::default();
        let opened = cx.open_window(options, |window, cx| {
            cx.new(|cx| Workspace::new(window, cx))
        });
        opened.unwrap()
    });
    let other = other.root(cx).unwrap();
    let this_id = this.entity_id();
    let chats = [this, other].map(|workspace| {
        cx.update(|window, cx| {
            workspace.update(cx, |it, cx| {
                it.open_folder(&project, window, cx).unwrap();
                let its = cx.weak_entity();
                let chats = cx.new(|cx| crate::agent_chats::AgentChats::new(its, window, cx));
                it.agent_chats = Some(chats.clone());
                // Of the other window one that is not shown.
                if cx.entity_id() == this_id {
                    return chats.read(cx).chat().clone();
                }
                let its = cx.weak_entity();
                let panel = chats.update(cx, |it, cx| it.add(its, window, cx));
                panel.read(cx).chat.clone()
            })
        })
    });
    // It asks whether agents may work in the folder, and starts nothing.
    let start = |at: usize, key: &AgentKey, cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            chats[at].update(cx, |it, cx| {
                it.start(key.clone(), crate::agent_chat::Aim::New, cx)
            })
        });
        cx.run_until_parked();
    };
    let one = crate::agents::tests::key("acme", "one");
    for at in [0, 1] {
        start(at, &key, cx);
        start(1 - at, &one, cx);
        tab.update(cx, |tab, cx| tab.undo_one(0, cx));
        cx.run_until_parked();
        assert!(not_done(&tab, cx).contains("there is a chat with it"));
        assert_eq!(names(&tab, cx), ["one", "Two"]);
    }
    start(1, &one, cx);
    tab.update_in(cx, |tab, _, cx| tab.undo_one(0, cx));
    cx.run_until_parked();
    assert_eq!(not_done(&tab, cx), "");
    assert_eq!(names(&tab, cx), ["one"]);
    cx.run_until_parked();
    remove_machine(&folder);
}

#[gpui::test]
fn what_there_is_already_is_said_before_it_is_taken(cx: &mut TestAppContext) {
    let folder = machine("tab-import-already");
    let (tab, cx) = open(&folder, vec![agent("acme", "one")], cx);
    let agents = tab.read_with(cx, |tab, _| tab.agents.clone());
    let all = r#"{"One": {"command": "one"}, "0ne": {"command": "b"}, "New": {"command": "c"},
                  "New": {"command": "d"}}"#;
    show(&tab, &folder, all, cx);
    for (at, said) in [(0, ["same", "taken"]), (1, ["alike"; 2])] {
        for said in said {
            assert!(
                is_drawn(&format!("agents-import-{at}-{said}"), cx),
                "{said}"
            );
            let names = format!("agents-import-{at}-{said}-names");
            assert!(is_drawn(&names, cx), "{said}");
        }
    }
    let said = |name: &str, command: &str, cx: &mut VisualTestContext| {
        let its = OwnAgent {
            name: name.into(),
            options: AgentOptions {
                command: Some(command.into()),
                ..AgentOptions::default()
            },
            ..OwnAgent::default()
        };
        let notes = agents.read_with(cx, |it, _| there_already(&its, it));
        let notes = notes
            .into_iter()
            .map(|it| format!("{} {}", it.id, it.names));
        notes.collect::<Vec<_>>()
    };
    assert_eq!(said("One", "one", cx), ["same one", "taken One 2"]);
    assert_eq!(said("0ne", "b", cx), ["alike one"]);
    assert_eq!(said("New", "d", cx), [""; 0]);
    // What is not copied is not compared, and the words are true.
    let secret = r#"{"One": {"command": "one", "env": {"API_KEY": "hush"}}}"#;
    show(&tab, &folder, secret, cx);
    let said_of = |at: usize, cx: &mut VisualTestContext| {
        let notes = tab.read_with(cx, |tab, cx| {
            let import = tab.import.as_ref().unwrap();
            import.there_already(at, tab.agents.read(cx))
        });
        notes.into_iter().map(|it| it.says).collect::<Vec<_>>()
    };
    let same = "Once imported it has the same command, arguments and variables as:";
    assert_eq!(said_of(0, cx)[0], same);
    show(&tab, &folder, all, cx);
    // Taken all the same, and then the other of its name is not free any more.
    click("agents-import-0", cx);
    click("agents-import-2", cx);
    wait_for_the_look(&agents, cx);
    assert_eq!(names(&tab, cx), ["one", "One 2", "New"]);
    // It is not said to be the same as itself.
    assert_eq!(said_of(0, cx), [""; 0]);
    assert_eq!(said("New", "d", cx), ["taken New 2"]);
    assert!(is_drawn("agents-import-3-taken", cx));
    remove_machine(&folder);
}

#[gpui::test]
fn the_list_goes_to_what_was_imported(cx: &mut TestAppContext) {
    let folder = machine("tab-import-list");
    let ids = (10..70).map(|at| format!("a{at}"));
    let all = ids.map(|id| agent("acme", &id)).collect();
    let (tab, cx) = open(&folder, all, cx);
    let agents = tab.read_with(cx, |tab, _| tab.agents.clone());
    cx.simulate_resize(size(px(1000.0), px(900.0)));
    show(&tab, &folder, r#"{"Two": {"command": "a"}}"#, cx);
    press("down enter escape", cx);
    wait_for_the_look(&agents, cx);
    cx.run_until_parked();
    // The last by name.
    let at = tab.read_with(cx, |tab, _| {
        let state = tab.scroll.0.borrow();
        state.base_handle.offset().y
    });
    assert!(at < px(-700.0), "{at}");
    remove_machine(&folder);
}

#[gpui::test]
fn the_command_asks_for_the_file_in_the_agents_tab(cx: &mut TestAppContext) {
    let folder = machine("tab-import-command");
    let (tab, cx) = open(&folder, vec![agent("acme", "one")], cx);
    // The dialog would panic here: something is refused first.
    write("agent-field-Env", "MY_TOKEN=hush", cx);
    cx.dispatch_action(crate::ImportAgents);
    cx.run_until_parked();
    assert!(refused(&tab, Part::Env, cx).contains("keychain"));
    assert!(tab.read_with(cx, |tab, _| tab.is_held));
    remove_machine(&folder);
}

#[test]
fn what_is_not_taken_is_said() {
    let names = |all: &[&str]| all.iter().map(|it| (*it).to_owned()).collect::<Vec<_>>();
    assert!(not_taken(&[]).is_none());
    let plain = not_taken(&names(&["mode"])).unwrap();
    assert!(plain.names == "mode" && !plain.says.contains("MCP"));
    let mcp = not_taken(&names(&["default_mcp_settings", "x"])).unwrap();
    assert!(mcp.names == "default_mcp_settings, x" && mcp.says.contains("No MCP server"));

    let env = [("LOG".to_owned(), "quiet".to_owned())].into();
    let agent = Importable {
        agent: OwnAgent {
            options: AgentOptions {
                env: Some(env),
                args: Some(names(&["a  b\u{421}"])),
                ..AgentOptions::default()
            },
            ..OwnAgent::default()
        },
        secrets: names(&["API_KEY"]),
        unknown: names(&["mode"]),
    };
    // Nothing of the file is in the words of xmide, and no value is anywhere.
    let all = notes(&agent);
    let ids: Vec<_> = all.iter().map(|it| (it.id, &*it.names)).collect();
    let signs = "\u{fffd}, \u{2423}";
    let expected = [
        ("variables", "LOG"),
        ("secrets", "API_KEY"),
        ("unknown", "mode"),
        ("signs", signs),
        ("letters", "\u{421} (U+0421)"),
    ];
    assert_eq!(ids, expected);
    for text in ["LOG", "API_KEY", "mode", "quiet", "\u{421}"] {
        assert!(all.iter().all(|it| !it.says.contains(text)), "{text}");
    }
}
