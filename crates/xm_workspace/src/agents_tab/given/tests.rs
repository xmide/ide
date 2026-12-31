use gpui::TestAppContext;
use xm_project::{Address, agent_in_file};

use super::super::connectors::tests::{Page, address, program};
use super::super::tests::{click, write};
use super::*;
use crate::agents::tests::{agent, wait_for_the_look, write_program};

const PROBLEM: &str = "agents-given-problem";
const NOT_KNOWN: &str = "agents-given-not-known";

fn key() -> AgentKey {
    AgentKey {
        owner: "acme".into(),
        id: "one".into(),
    }
}

/// Whether it is drawn, and not only was: what is there is as wide as the window leaves it.
fn is_drawn_now(page: &mut Page, selector: &'static str) -> bool {
    let widths = [1100.0, 1050.0, 1000.0].map(|width| {
        page.cx.simulate_resize(gpui::size(px(width), px(3000.0)));
        page.cx.run_until_parked();
        page.cx.debug_bounds(selector).map(|it| it.size.width)
    });
    let [first, second, third] = widths;
    third.is_some() && first != second && second != third && first != third
}

/// How each is shown.
fn states(page: &mut Page) -> Vec<&'static str> {
    let takes = page.tab.read_with(page.cx, |tab, cx| {
        let takes = tab.agents.read(cx).takes_addresses(&key());
        let state = |it: &(String, Connector)| {
            let is_on = it.1.is_for("acme", "one");
            match (is_on, no_use(&it.1, takes, "").is_some()) {
                (true, _) => "on",
                (false, false) => "off",
                (false, true) => "none",
            }
        };
        tab.usable().iter().map(state).collect::<Vec<_>>()
    });
    for (at, state) in takes.iter().enumerate() {
        let name = format!("agents-given-{at}-{state}");
        assert!(is_drawn_now(page, name.clone().leak()), "{name}");
    }
    takes
}

/// The names of those that are given to the agent, by the files.
fn given(page: &Page) -> Vec<String> {
    let all = page.kept.all().into_iter().filter_map(|it| it.1.ok());
    let its = all.filter(|it| it.is_for("acme", "one"));
    its.map(|it| it.name).collect()
}

fn says(page: &mut Page, takes: bool) {
    let folder = page.folder.clone();
    let agents = page.tab.read_with(page.cx, |tab, _| tab.agents.clone());
    agents.update(page.cx, |it, cx| {
        let started = it.launch(&key(), &folder).unwrap();
        it.set_takes_addresses(&key(), &started, takes, cx);
    });
    page.cx.run_until_parked();
}

fn has_keyboard(page: &mut Page) -> bool {
    let tab = page.tab.clone();
    let has = |tab: &mut AgentsTab, window: &mut Window, _: &mut Context<AgentsTab>| {
        tab.given.focus.is_focused(window)
    };
    tab.update_in(page.cx, has)
}

#[gpui::test]
fn a_connector_is_given_and_taken_with_the_mouse_and_the_keyboard(cx: &mut TestAppContext) {
    let all = [
        program("github", &["TOKEN"]),
        address("mail", Some("https://a.example")),
    ];
    let mut page = Page::new("given-switch", &all, cx);
    page.cx.simulate_resize(gpui::size(px(1000.0), px(3000.0)));
    page.cx.run_until_parked();
    assert_eq!(states(&mut page), ["on", "off"]);
    click("agents-given-1-off", page.cx);
    assert_eq!(states(&mut page), ["on", "on"]);
    assert_eq!(given(&page), ["github", "mail"]);
    // What else is in the files is as it was, with who else has it.
    let kept = page.kept.all();
    let agents = &kept[0].1.as_ref().unwrap().agents;
    assert!(agents.contains(&agent_in_file("gone", "it")));
    let mail = Connector {
        agents: [agent_in_file("acme", "one")].into(),
        ..all[1].clone()
    };
    assert_eq!(kept[1].1.as_ref(), Ok(&mail));

    page.cx.simulate_keystrokes("up space");
    assert_eq!(states(&mut page), ["off", "on"]);
    // At once again, before it was read again.
    page.cx.simulate_keystrokes("enter");
    assert_eq!(states(&mut page), ["on", "on"]);
    page.cx.simulate_keystrokes("down enter");
    assert_eq!(given(&page), ["github"]);
    // A key that is held down does not switch it on and off.
    let keystroke = gpui::Keystroke::parse("enter").unwrap();
    page.cx.simulate_event(KeyDownEvent {
        keystroke,
        is_held: true,
    });
    assert_eq!(states(&mut page), ["on", "off"]);
    assert!(!page.is_drawn(PROBLEM));
    // Nobody asked the keychain for anything.
    assert!(page.memory.take_asked().is_empty());
    crate::agents::tests::remove_machine(&page.folder);
}

#[gpui::test]
fn the_keys_go_from_the_tools_to_the_connectors_and_back(cx: &mut TestAppContext) {
    let all = [program("github", &[]), program("other", &[])];
    let mut page = Page::new("given-keys", &all, cx);
    page.cx.simulate_resize(gpui::size(px(1000.0), px(3000.0)));
    page.cx.run_until_parked();
    let tab = page.tab.clone();
    let to_tools = |tab: &mut AgentsTab, cx: &mut Context<AgentsTab>| tab.focus_tools(cx);
    tab.update(page.cx, to_tools);
    page.cx.run_until_parked();
    assert!(!has_keyboard(&mut page));
    page.cx.simulate_keystrokes("down down down");
    assert!(has_keyboard(&mut page));
    page.cx.simulate_keystrokes("space");
    assert_eq!(given(&page), ["github"]);
    page.cx.simulate_keystrokes("up up");
    assert!(!has_keyboard(&mut page));
    crate::agents::tests::remove_machine(&page.folder);
}

#[gpui::test]
fn one_that_the_agent_does_not_take_has_the_reason_and_no_switch(cx: &mut TestAppContext) {
    let on = Connector {
        agents: [agent_in_file("acme", "one")].into(),
        ..address("mail", Some("https://a.example"))
    };
    let sse = Address {
        url: Some("https://c.example".into()),
        url_in_keychain: None,
        headers_in_keychain: [].into(),
    };
    let all = [
        address("house", None),
        on,
        program("github", &[]),
        Connector {
            server: Server::Sse(sse),
            ..address("old", None)
        },
    ];
    let mut page = Page::new("given-none", &all, cx);
    page.cx.simulate_resize(gpui::size(px(1000.0), px(3000.0)));
    page.cx.run_until_parked();
    assert_eq!(states(&mut page), ["off", "on", "on", "off"]);
    assert!(page.is_drawn(NOT_KNOWN));
    says(&mut page, false);
    assert_eq!(states(&mut page), ["none", "on", "on", "none"]);
    // A click does nothing, and neither does a key.
    click("agents-given-0-none", page.cx);
    assert_eq!(given(&page), ["mail", "github"]);
    page.cx.simulate_keystrokes("enter");
    assert_eq!(given(&page), ["mail", "github"]);
    // What is on can be switched off, and not on again.
    click("agents-given-1-on", page.cx);
    assert_eq!(states(&mut page), ["none", "none", "on", "none"]);
    says(&mut page, true);
    assert_eq!(states(&mut page), ["off", "off", "on", "off"]);
    assert_eq!(given(&page), ["github"]);
    crate::agents::tests::remove_machine(&page.folder);
}

/// It is said once, over them, and also before the user has any.
#[gpui::test]
fn an_agent_that_takes_none_says_so_and_has_no_switches(cx: &mut TestAppContext) {
    const NONE: &str = "agents-given-none";
    let all = [
        program("github", &["TOKEN"]),
        address("mail", Some("https://a.example")),
        program("other", &[]),
    ];
    let mut page = Page::new("given-takes-none", &all, cx);
    page.cx.simulate_resize(gpui::size(px(1000.0), px(3000.0)));
    let agents = page.tab.read_with(page.cx, |tab, _| tab.agents.clone());
    let is = |page: &mut Page, takes: Option<bool>| {
        agents.update(page.cx, |it, cx| it.pretend_takes(&key(), takes, cx));
        page.cx.run_until_parked();
        [NONE, NOT_KNOWN].map(|it| is_drawn_now(page, it))
    };
    assert_eq!(is(&mut page, Some(true)), [false, true]);
    assert_eq!(is(&mut page, Some(false)), [true, false]);
    // What is on can be switched off, and not on again.
    for row in ["agents-given-1-none", "agents-given-2-on"] {
        assert!(is_drawn_now(&mut page, row), "{row}");
        click(row, page.cx);
    }
    assert_eq!(given(&page), ["github"]);
    page.cx.simulate_keystrokes("enter");
    assert_eq!(given(&page), ["github"]);
    assert!(is_drawn_now(&mut page, "agents-given-2-none"));
    assert_eq!(is(&mut page, None), [false, true]);
    assert!(is_drawn_now(&mut page, "agents-given-1-off"));
    crate::agents::tests::remove_machine(&page.folder);
}

#[gpui::test]
fn one_that_was_changed_meanwhile_is_not_switched_and_it_is_said(cx: &mut TestAppContext) {
    let was = program("github", &[]);
    let mut page = Page::new("given-changed", std::slice::from_ref(&was), cx);
    page.cx.simulate_resize(gpui::size(px(1000.0), px(3000.0)));
    page.cx.run_until_parked();
    // By another copy of xmide, which this one does not hear of.
    let now = Connector {
        folder: Some("/work/site".into()),
        ..was.clone()
    };
    let id = page.kept.all().remove(0).0;
    page.kept.write(&id, &was, &now).unwrap();
    click("agents-given-0-on", page.cx);
    assert_eq!(page.kept.all(), [(id.clone(), Ok(now.clone()))]);
    page.cx.run_until_parked();
    assert!(page.is_drawn(PROBLEM));
    // It was read again: now it goes.
    click("agents-given-0-on", page.cx);
    assert!(given(&page).is_empty());
    let problem = |tab: &AgentsTab, _: &_| tab.given.problem.clone();
    assert_eq!(page.tab.read_with(page.cx, problem), None);

    // One whose file is wrong has no row, and it is said that there is one.
    std::fs::write(page.kept.file(&id), "name = 1").unwrap();
    page.cx.update(|_, cx| cx.set_global(ConnectorsChanged));
    page.cx.run_until_parked();
    assert!(states(&mut page).is_empty() && page.is_drawn("agents-given-note"));
    // The keyboard is not in a list that is gone.
    assert!(!has_keyboard(&mut page));
    click("agents-given-all", page.cx);
    assert!(page.is_drawn("agents-connectors-page"));
    crate::agents::tests::remove_machine(&page.folder);
}

#[gpui::test]
fn a_program_that_is_not_found_is_said_until_it_is_there(cx: &mut TestAppContext) {
    let all = [
        program("github", &[]),
        address("mail", Some("https://a.example")),
    ];
    let mut page = Page::new("given-program", &all, cx);
    let agents = page.tab.read_with(page.cx, |tab, _| tab.agents.clone());
    wait_for_the_look(&agents, page.cx);
    page.cx.run_until_parked();
    let id = page.kept.all().remove(0).0;
    let not_found = |page: &mut Page| {
        page.tab
            .read_with(page.cx, |tab, _| tab.given.not_found.clone())
    };
    // As a chat says it.
    let why = "Its program was not found: npx.".to_owned();
    assert_eq!(not_found(&mut page), [(id, why)].into());
    write_program(&page.folder.join("npx"), "echo");
    click("agents-look-again", page.cx);
    wait_for_the_look(&agents, page.cx);
    page.cx.run_until_parked();
    assert!(not_found(&mut page).is_empty());
    // It is looked for in the PATH that it has itself, once its file says so.
    let (id, was) = page.kept.all().remove(0);
    let was = was.unwrap();
    let mut now = was.clone();
    if let Server::Program { env, .. } = &mut now.server {
        env.insert("PATH".into(), "/not/there".into());
    }
    page.kept.write(&id, &was, &now).unwrap();
    page.cx.update(|_, cx| cx.set_global(ConnectorsChanged));
    page.cx.run_until_parked();
    assert_eq!(not_found(&mut page).len(), 1);
    crate::agents::tests::remove_machine(&page.folder);
}

#[gpui::test]
fn what_was_typed_in_the_form_stays_when_it_is_switched(cx: &mut TestAppContext) {
    let mut page = Page::new("given-form", &[program("github", &[])], cx);
    page.cx.simulate_resize(gpui::size(px(1000.0), px(3000.0)));
    let form = page.edit();
    write("connector-field-Name", "hub", page.cx);
    // To the agent again, whose page has the switch.
    page.cx.dispatch_action(crate::OpenAgents);
    page.cx.run_until_parked();
    page.cx.simulate_keystrokes("escape");
    page.cx.run_until_parked();
    click("agents-given-0-on", page.cx);
    assert!(given(&page).is_empty());
    let show = |it: &mut crate::Workspace, window: &mut Window, cx: &mut Context<_>| {
        it.show_tab(form.entity_id(), window, cx);
    };
    page.workspace().update_in(page.cx, show);
    page.cx.run_until_parked();
    assert!(!is_drawn_now(&mut page, "connector-news"));
    click("connector-save", page.cx);
    // The name is that of the form, and who has it that of the switch.
    assert_eq!((page.names(), given(&page)), (vec!["hub".into()], vec![]));
    // Neither is what was ticked in the form, while another one goes.
    click("connector-agent-acme/one", page.cx);
    let (id, was) = (page.kept.all().remove(0).0, page.first());
    assert!(was.agents.contains(&agent_in_file("gone", "it")));
    let now = Connector {
        agents: [].into(),
        ..was.clone()
    };
    page.kept.write(&id, &was, &now).unwrap();
    page.cx.update(|_, cx| cx.set_global(ConnectorsChanged));
    page.cx.run_until_parked();
    click("connector-save", page.cx);
    assert_eq!(page.first().agents, [agent_in_file("acme", "one")].into());
    crate::agents::tests::remove_machine(&page.folder);
}

#[gpui::test]
fn one_that_was_changed_by_hand_is_seen_on_coming_back_to_the_window(cx: &mut TestAppContext) {
    let was = program("github", &[]);
    let mut page = Page::new("given-by-hand", std::slice::from_ref(&was), cx);
    page.cx.simulate_resize(gpui::size(px(1000.0), px(3000.0)));
    page.cx.run_until_parked();
    click("agents-given-0-on", page.cx);
    assert!(has_keyboard(&mut page));
    page.cx.deactivate_window();
    let id = page.kept.all().remove(0).0;
    page.kept.write(&id, &page.first(), &was).unwrap();
    page.cx.update(|window, _| window.activate_window());
    page.cx.run_until_parked();
    assert_eq!(states(&mut page), ["on"]);
    crate::agents::tests::remove_machine(&page.folder);
}

#[gpui::test]
fn the_keyboard_does_not_go_to_the_switches_of_another_agent(cx: &mut TestAppContext) {
    let mut page = Page::new("given-other", &[program("github", &[])], cx);
    page.cx.simulate_resize(gpui::size(px(1000.0), px(3000.0)));
    let agents = page.tab.read_with(page.cx, |tab, _| tab.agents.clone());
    agents.update(page.cx, |it, cx| it.register(agent("acme", "two"), cx));
    wait_for_the_look(&agents, page.cx);
    page.cx.run_until_parked();
    let go_to = |page: &mut Page, id: &str| {
        let key = AgentKey {
            id: id.into(),
            ..key()
        };
        page.workspace().update_in(page.cx, |it, window, cx| {
            it.go_to_agent_connectors(key, window, cx);
        });
        page.cx.run_until_parked();
        let chosen = |tab: &AgentsTab, _: &_| tab.chosen.clone().unwrap().id.to_string();
        (page.tab.read_with(page.cx, chosen), has_keyboard(page))
    };
    // What is refused is to be seen before it is lost: the first agent stays.
    write("agent-field-Command", "one", page.cx);
    assert_eq!(go_to(&mut page, "two"), ("one".into(), false));
    assert_eq!(go_to(&mut page, "two"), ("two".into(), true));
    // One whose plugin is gone.
    assert_eq!(go_to(&mut page, "gone").0, "two");
    crate::agents::tests::remove_machine(&page.folder);
}

#[gpui::test]
fn one_whose_save_did_not_end_is_switched_and_stays_so(cx: &mut TestAppContext) {
    let half = Connector {
        half_saved: ["TOKEN".to_owned()].into(),
        ..program("github", &["TOKEN"])
    };
    let mut page = Page::new("given-half", &[half.clone(), program("other", &[])], cx);
    page.cx.simulate_resize(gpui::size(px(1000.0), px(3000.0)));
    page.cx.run_until_parked();
    assert!(page.is_drawn("agents-given-0-half-saved"));
    assert!(!page.is_drawn("agents-given-1-half-saved"));
    click("agents-given-0-on", page.cx);
    assert_eq!(states(&mut page), ["off", "on"]);
    // A switch is no save: its secrets are as they were.
    let now = page.kept.all().remove(0).1.unwrap();
    assert_eq!(now.half_saved, half.half_saved);
    crate::agents::tests::remove_machine(&page.folder);
}

#[gpui::test]
fn one_that_is_being_saved_is_not_switched_meanwhile(cx: &mut TestAppContext) {
    let mut page = Page::new("given-saving", &[program("github", &["TOKEN"])], cx);
    page.cx.simulate_resize(gpui::size(px(1000.0), px(3000.0)));
    page.cx.run_until_parked();
    let id = page.kept.all().remove(0).0;
    let saving = Changing::of(&id).unwrap();
    click("agents-given-0-on", page.cx);
    assert_eq!(given(&page), ["github"]);
    assert!(is_drawn_now(&mut page, PROBLEM));
    drop(saving);
    click("agents-given-0-on", page.cx);
    assert!(given(&page).is_empty());
    assert!(!is_drawn_now(&mut page, PROBLEM));
    // It does not keep others from it afterwards.
    assert!(Changing::of(&id).is_ok());
    crate::agents::tests::remove_machine(&page.folder);
}
