use std::fs;
use std::path::Path;

use gpui::{
    Entity, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, TestAppContext,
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
    assert!(is_drawn("agents-import-1-not-kept", cx));
    assert_eq!(names(&tab, cx), ["one"]);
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
