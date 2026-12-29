use std::fs;
use std::path::PathBuf;

use gpui::{Entity, TestAppContext, VisualTestContext};
use xm_project::{Address, agent_in_file};

use super::super::tests::{click, open};
use super::*;
use crate::agents::tests::{agent, machine, remove_machine, wait_for_the_look, write_program};
use crate::secrets::tests::Memory;

fn program(name: &str, secrets: &[&str]) -> Connector {
    Connector {
        name: name.into(),
        folder: None,
        agents: [agent_in_file("acme", "one"), agent_in_file("gone", "it")].into(),
        server: Server::Program {
            command: "npx".into(),
            args: vec!["-y".into()],
            env: [].into(),
            env_in_keychain: secrets.iter().map(ToString::to_string).collect(),
            args_not_secret: [].into(),
            env_not_secret: [].into(),
        },
    }
}

fn address(name: &str, url: Option<&str>) -> Connector {
    Connector {
        folder: Some("/work/site".into()),
        agents: [].into(),
        server: Server::Http(Address {
            url: url.map(Into::into),
            url_in_keychain: url.is_none().then(|| "of the house".into()),
            headers_in_keychain: ["X-Key".into()].into(),
        }),
        ..program(name, &[])
    }
}

/// The Agents tab of a machine with one agent, and an empty keychain.
struct Page<'a> {
    folder: PathBuf,
    kept: KeptConnectors,
    memory: Memory,
    tab: Entity<AgentsTab>,
    cx: &'a mut VisualTestContext,
}

impl<'a> Page<'a> {
    fn new(name: &str, connectors: &[Connector], cx: &'a mut TestAppContext) -> Self {
        let folder = machine(name);
        write_program(&folder.join("one"), "echo 1.0.0");
        let memory = Memory::set(cx);
        let kept = KeptConnectors::new(&folder.join("sessions"));
        for connector in connectors {
            kept.add(connector).unwrap();
        }
        let (tab, cx) = open(&folder, vec![agent("acme", "one")], cx);
        Self {
            folder,
            kept,
            memory,
            tab,
            cx,
        }
    }

    fn is_drawn(&mut self, selector: &'static str) -> bool {
        self.cx.debug_bounds(selector).is_some()
    }
}

#[gpui::test]
fn nothing_is_shown_of_them_while_there_are_none(cx: &mut TestAppContext) {
    let mut page = Page::new("connectors-page-none", &[], cx);
    assert!(!page.is_drawn("agents-connectors"));
    // One is written by hand.
    page.kept.add(&program("github", &[])).unwrap();
    click("agents-look-again", page.cx);
    let agents = page.tab.read_with(page.cx, |tab, _| tab.agents.clone());
    wait_for_the_look(&agents, page.cx);
    assert!(page.is_drawn("agents-connectors"));
    remove_machine(&page.folder);
}

#[gpui::test]
fn each_is_told_by_what_it_is_where_it_counts_and_who_has_it(cx: &mut TestAppContext) {
    let all = [
        program("github", &["TOKEN"]),
        address(
            "mail",
            Some("https://mail.example.com:8080/key-in-path?id=more"),
        ),
        address("house", None),
    ];
    let mut page = Page::new("connectors-page", &all, cx);
    let said = page.tab.read_with(page.cx, |tab, cx| {
        let its = |it: &Connector| {
            let folder = counts_in(it.folder.as_deref());
            [
                what_it_is(&it.server),
                folder,
                given_to(it, tab.agents.read(cx)),
            ]
        };
        all.each_ref().map(its)
    });
    let only = "Only in /work/site, and not in folders inside it";
    let none = "Given to no agent";
    let expected = [
        [
            "Program: npx",
            "In every folder",
            "Given to one, and to 1 agent that xmide cannot find now",
        ],
        ["Address: mail.example.com:8080", only, none],
        [
            "Address: in the system's keychain (of the house)",
            only,
            none,
        ],
    ];
    assert_eq!(said, expected.map(|it| it.map(str::to_owned)));
    let to_gone = |ids: &[&str]| {
        let agents = ids.iter().map(|it| agent_in_file("gone", it)).collect();
        let connector = Connector {
            agents,
            ..program("x", &[])
        };
        page.tab
            .read_with(page.cx, |tab, cx| given_to(&connector, tab.agents.read(cx)))
    };
    let gone = [to_gone(&["a"]), to_gone(&["a", "b"])];
    let expected = [
        "Given only to 1 agent that xmide cannot find now",
        "Given only to 2 agents that xmide cannot find now",
    ];
    assert_eq!(gone, expected);

    // The page takes the place of the agent, and gives it back.
    assert!(page.is_drawn("agent-field-Command"));
    click("agents-connectors", page.cx);
    assert!(page.is_drawn("agents-connector-2"));
    let chosen = |page: &mut Page| {
        let part = |tab: &AgentsTab, _: &_| (tab.connectors.is_open, tab.connectors.chosen);
        page.tab.read_with(page.cx, part)
    };
    for (key, at) in [("down", 1), ("down", 2), ("down", 2), ("up", 1)] {
        page.cx.simulate_keystrokes(key);
        assert_eq!(chosen(&mut page), (true, at));
    }
    page.cx.simulate_keystrokes("escape");
    assert_eq!(chosen(&mut page), (false, 1));
    // The search has the keyboard again, and an agent that is chosen closes the page too.
    page.cx.run_until_parked();
    click("agents-connectors", page.cx);
    click("agents-row-acme-one", page.cx);
    assert!(!chosen(&mut page).0);
    // Nothing was asked of the keychain to show them.
    assert!(page.memory.asked().is_empty());
    remove_machine(&page.folder);
}

#[gpui::test]
fn one_whose_file_is_wrong_says_why_and_can_be_opened(cx: &mut TestAppContext) {
    let mut page = Page::new("connectors-page-wrong", &[program("github", &[])], cx);
    let id = page.kept.all().remove(0).0;
    let right = fs::read_to_string(page.kept.file(&id)).unwrap();
    fs::write(page.kept.file(&id), "name = 3").unwrap();
    click("agents-connectors", page.cx);
    let workspace = page
        .tab
        .read_with(page.cx, |tab, _| tab.workspace.upgrade().unwrap());
    // In a window of another machine it would be looked for there.
    for (machine, is_drawn) in [(Some("there"), false), (None, true)] {
        workspace.update(page.cx, |it, _| it.machine = machine.map(Into::into));
        page.tab.update(page.cx, |_, cx| cx.notify());
        page.cx.run_until_parked();
        assert_eq!(page.is_drawn("agents-connector-0-open"), is_drawn);
    }
    click("agents-connector-0-open", page.cx);
    let opened = workspace.read_with(page.cx, |it, _| {
        let files = it.open_files.iter();
        files.map(|it| it.path.clone()).collect::<Vec<_>>()
    });
    assert_eq!(opened, [page.kept.file(&id)]);
    // The file has the keyboard, and not the page behind it.
    page.cx.simulate_input("x");
    let text = workspace.read_with(page.cx, |it, cx| {
        let editor = it.active_editor(cx).unwrap();
        editor.read(cx).buffer().text()
    });
    assert_eq!(text, "xname = 3");
    // It is mended, and the user comes back.
    fs::write(page.kept.file(&id), right).unwrap();
    page.cx.dispatch_action(crate::OpenAgents);
    page.cx.run_until_parked();
    let is_right = |tab: &AgentsTab, _: &_| tab.connectors.kept.as_ref().unwrap()[0].1.is_ok();
    assert!(page.tab.read_with(page.cx, is_right));
    remove_machine(&page.folder);
}
