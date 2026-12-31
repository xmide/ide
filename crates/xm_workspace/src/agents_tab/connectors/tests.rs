use std::fs;
use std::path::PathBuf;

use gpui::{Entity, TestAppContext, VisualTestContext};
use xm_project::{Address, agent_in_file};

use super::super::tests::{click, open};
use super::*;
use crate::agents::tests::{agent, machine, remove_machine, wait_for_the_look, write_program};
use crate::kept_form::KeptForm;
use crate::kept_secrets::MOMENT;
use crate::secrets::tests::Memory;
use crate::secrets::{Secret, Secrets};

/// What macOS says when the user refuses.
const REFUSED: &str = "delete password failed: -128";

pub(crate) fn program(name: &str, secrets: &[&str]) -> Connector {
    Connector {
        name: name.into(),
        folder: None,
        agents: [agent_in_file("acme", "one"), agent_in_file("gone", "it")].into(),
        half_saved: [].into(),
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

pub(crate) fn address(name: &str, url: Option<&str>) -> Connector {
    Connector {
        folder: Some("/work/site".into()),
        agents: [].into(),
        half_saved: [].into(),
        server: Server::Http(Address {
            url: url.map(Into::into),
            url_in_keychain: url.is_none().then(|| "of the house".into()),
            headers_in_keychain: ["X-Key".into()].into(),
        }),
        ..program(name, &[])
    }
}

/// The Agents tab of a machine with one agent, and an empty keychain.
pub(crate) struct Page<'a> {
    pub folder: PathBuf,
    pub kept: KeptConnectors,
    pub memory: Memory,
    pub tab: Entity<AgentsTab>,
    pub cx: &'a mut VisualTestContext,
}

impl<'a> Page<'a> {
    pub(crate) fn new(name: &str, connectors: &[Connector], cx: &'a mut TestAppContext) -> Self {
        let folder = machine(name);
        write_program(&folder.join("one"), "echo 1.0.0");
        let memory = Memory::set(cx);
        let kept = KeptConnectors::new(&folder.join("sessions"));
        for connector in connectors {
            let owner = secret_owner(&kept.add(connector).unwrap());
            for name in secret_names(connector) {
                let secret = Secret::new("hush".into());
                let its = secrets_saved_for(connector);
                let written = cx.update(|cx| Secrets::write(&owner, &name, &its, secret, cx));
                assert_eq!(cx.executor().block_test(written), Ok(()));
            }
        }
        let (tab, cx) = open(&folder, vec![agent("acme", "one")], cx);
        memory.take_asked();
        Self {
            folder,
            kept,
            memory,
            tab,
            cx,
        }
    }

    pub(crate) fn names(&self) -> Vec<String> {
        let all = self.kept.all().into_iter();
        all.map(|(id, it)| it.map_or(id, |it| it.name)).collect()
    }

    /// The names in the page, of those that can be used.
    pub(crate) fn listed(&mut self) -> Vec<String> {
        self.tab.read_with(self.cx, |tab, _| {
            let kept = tab.connectors.list.kept.iter().flatten();
            let names = kept.filter_map(|it| it.1.as_ref().ok());
            names.map(|it| it.name.clone()).collect()
        })
    }

    fn problem(&mut self) -> String {
        let problem = |tab: &AgentsTab, _: &_| tab.connectors.list.problem.clone();
        self.tab.read_with(self.cx, problem).unwrap_or_default().1
    }

    pub(crate) fn is_drawn(&mut self, selector: &'static str) -> bool {
        self.cx.debug_bounds(selector).is_some()
    }

    /// Asks to remove the first, and says yes.
    fn remove(&mut self) {
        click("agents-connector-0-remove", self.cx);
        self.cx.simulate_prompt_answer("Remove");
        self.cx.run_until_parked();
    }
}

#[gpui::test]
fn one_that_was_written_by_hand_is_found_by_looking_again(cx: &mut TestAppContext) {
    let mut page = Page::new("connectors-page-none", &[], cx);
    click("agents-connectors", page.cx);
    assert!(page.listed().is_empty() && page.is_drawn("agents-connectors-none"));
    page.kept.add(&program("github", &[])).unwrap();
    click("agents-look-again", page.cx);
    let agents = page.tab.read_with(page.cx, |tab, _| tab.agents.clone());
    wait_for_the_look(&agents, page.cx);
    assert_eq!(page.listed(), ["github"]);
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
    let expected_of_one = "Given to one, and to 1 agent that xmide cannot find now";
    let expected = [
        ["Program: npx", "In every folder", expected_of_one],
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
    // One that is ticked and takes none is not said to have it.
    let agents = page.tab.read_with(page.cx, |tab, _| tab.agents.clone());
    let one = agent("acme", "one").key;
    let mut told = |takes| {
        agents.update(page.cx, |it, cx| it.pretend_takes(&one, takes, cx));
        page.tab
            .read_with(page.cx, |tab, cx| given_to(&all[0], tab.agents.read(cx)))
    };
    let none =
        "Given only to 1 agent that xmide cannot find now. Not to one, which takes no connectors";
    assert_eq!([told(Some(false)), told(None)], [none, expected_of_one]);

    // The page takes the place of the agent, and gives it back.
    assert!(page.is_drawn("agent-field-Command"));
    click("agents-connectors", page.cx);
    assert!(page.is_drawn("agents-connector-2") && !page.is_drawn("agents-connectors-problem"));
    let chosen = |page: &mut Page| {
        let part =
            |tab: &AgentsTab, _: &_| (tab.connectors.list.is_open, tab.connectors.list.chosen);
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
fn one_whose_save_did_not_end_says_so_and_can_be_edited(cx: &mut TestAppContext) {
    let half = Connector {
        half_saved: ["TOKEN".to_owned()].into(),
        ..program("half", &["TOKEN"])
    };
    let all = [half, program("whole", &["TOKEN"])];
    let mut page = Page::new("connectors-page-half", &all, cx);
    click("agents-connectors", page.cx);
    assert!(page.is_drawn("agents-connector-0-half-saved"));
    assert!(!page.is_drawn("agents-connector-1-half-saved"));
    assert!(page.is_drawn("agents-connector-0-edit"));
    remove_machine(&page.folder);
}

#[gpui::test]
fn a_new_one_is_made_with_the_keyboard(cx: &mut TestAppContext) {
    let all = [program("github", &[])];
    let mut page = Page::new("connectors-page-new-key", &all, cx);
    click("agents-connectors", page.cx);
    page.cx.simulate_keystrokes("tab");
    page.press("enter");
    // Not the chosen one of the list.
    let form = page.form();
    assert_eq!(form.read_with(page.cx, |it, _| it.title()), "New Connector");
    // From New Connector the keys do nothing to that one either, and Tab goes back to it.
    page.cx.dispatch_action(crate::OpenConnectors);
    page.cx.run_until_parked();
    page.cx.simulate_keystrokes("tab backspace");
    assert!(!page.cx.has_pending_prompt());
    page.cx.simulate_keystrokes("shift-tab backspace");
    assert!(page.cx.has_pending_prompt());
    page.cx.simulate_prompt_answer("Cancel");
    remove_machine(&page.folder);
}

#[gpui::test]
fn one_is_removed_with_its_secrets_after_a_question(cx: &mut TestAppContext) {
    let all = [
        program("github", &["TOKEN", "KEY"]),
        address("house", None),
        program("last", &[]),
        program("lost", &[]),
    ];
    let mut page = Page::new("connectors-page-remove", &all, cx);
    click("agents-connectors", page.cx);
    // Of the last one the one before takes the place.
    page.cx.simulate_keystrokes("down down down backspace");
    page.cx.simulate_prompt_answer("Remove");
    page.cx.run_until_parked();
    page.cx.simulate_keystrokes("backspace");
    page.cx.simulate_prompt_answer("Remove");
    page.cx.run_until_parked();
    assert_eq!(page.names(), ["github", "house"]);
    page.cx.simulate_keystrokes("up");
    page.cx.simulate_keystrokes("backspace");
    page.cx.simulate_prompt_answer("Cancel");
    page.cx.run_until_parked();
    assert_eq!(page.names(), ["github", "house"]);
    assert_eq!(page.memory.entries().len(), 4);

    page.remove();
    assert_eq!(
        (page.names(), page.problem()),
        (vec!["house".into()], String::new())
    );
    assert_eq!(page.memory.entries().len(), 2);
    // The next took its place. Its address goes too, which is a secret itself.
    page.cx.simulate_keystrokes("backspace");
    page.cx.simulate_prompt_answer("Remove");
    page.cx.run_until_parked();
    assert_eq!(page.names(), Vec::<String>::new());
    assert_eq!(page.memory.entries(), Vec::<String>::new());
    remove_machine(&page.folder);
}

#[gpui::test]
fn one_whose_secret_stays_is_there_to_try_again(cx: &mut TestAppContext) {
    let all = [program("github", &["KEY", "TOKEN"])];
    let mut page = Page::new("connectors-page-refused", &all, cx);
    page.memory.refuse("/TOKEN", REFUSED);
    click("agents-connectors", page.cx);
    page.remove();
    let why = "Not removed: the secret TOKEN is still in the system's keychain. The system's \
               keychain did not allow it.";
    assert!(page.problem().starts_with(why), "{}", page.problem());
    assert!(page.is_drawn("agents-connectors-problem"));
    // With the names of both.
    assert_eq!(page.kept.all()[0].1, Ok(all[0].clone()));
    page.memory.refuse("/NONE", "");
    page.remove();
    assert_eq!((page.names(), page.problem()), (Vec::new(), String::new()));
    assert!(page.memory.entries().is_empty());
    remove_machine(&page.folder);
}

#[gpui::test]
fn the_window_does_not_wait_for_the_keychain(cx: &mut TestAppContext) {
    let mut page = Page::new(
        "connectors-page-silent",
        &[program("github", &["TOKEN"])],
        cx,
    );
    let silent = page.memory.ignore("/TOKEN");
    click("agents-connectors", page.cx);
    page.remove();
    let is_long = |page: &mut Page| {
        let removing =
            |tab: &AgentsTab, _: &_| tab.connectors.list.removing.as_ref().map(|it| it.1);
        page.tab.read_with(page.cx, removing)
    };
    assert_eq!(is_long(&mut page), Some(false));
    // It is asked once, whatever is pressed meanwhile.
    page.cx.simulate_keystrokes("backspace");
    assert!(!page.cx.has_pending_prompt());
    page.cx.executor().advance_clock(MOMENT);
    page.cx.run_until_parked();
    assert_eq!(is_long(&mut page), Some(true));
    // It goes on also if the page is left.
    click("agents-row-acme-one", page.cx);
    assert_eq!(page.names(), ["github"]);
    drop(silent);
    page.cx.run_until_parked();
    assert_eq!((page.names(), is_long(&mut page)), (Vec::new(), None));
    remove_machine(&page.folder);
}

#[gpui::test]
fn one_that_changed_meanwhile_is_not_removed(cx: &mut TestAppContext) {
    let mut page = Page::new(
        "connectors-page-changed",
        &[program("github", &["KEY"])],
        cx,
    );
    click("agents-connectors", page.cx);
    click("agents-connector-0-remove", page.cx);
    // Another window gives it one secret more.
    let (id, was) = page.kept.all().remove(0);
    let now = program("github", &["KEY", "TOKEN"]);
    page.kept.write(&id, &was.unwrap(), &now).unwrap();
    page.cx.simulate_prompt_answer("Remove");
    page.cx.run_until_parked();
    assert!(page.problem().contains("it was changed meanwhile"));
    assert!(page.memory.asked().is_empty());
    page.remove();
    assert_eq!(page.names(), Vec::<String>::new());
    assert_eq!(page.memory.asked().len(), 2);
    remove_machine(&page.folder);
}

#[gpui::test]
fn one_that_changed_while_the_keychain_was_asked_stays(cx: &mut TestAppContext) {
    let all = [program("other", &[]), program("github", &["KEY"])];
    let mut page = Page::new("connectors-page-changed-late", &all, cx);
    let silent = page.memory.ignore("/KEY");
    click("agents-connectors", page.cx);
    page.cx.simulate_keystrokes("down backspace");
    page.cx.simulate_prompt_answer("Remove");
    page.cx.run_until_parked();
    // Another window gives it one secret more, which nobody would know of without the file.
    let (id, was) = page.kept.all().remove(1);
    let now = program("github", &["KEY", "TOKEN"]);
    page.kept.write(&id, &was.unwrap(), &now).unwrap();
    drop(silent);
    page.cx.run_until_parked();
    assert_eq!(page.names(), ["other", "github"]);
    let why = "Not removed: it was changed meanwhile. These secrets of it are gone from the \
               system's keychain already: KEY.";
    assert_eq!(page.problem(), why);
    // It is said where the user looks: at that one.
    let mut top = |selector| page.cx.debug_bounds(selector).unwrap().top();
    assert!(top("agents-connectors-problem") > top("agents-connector-1"));
    remove_machine(&page.folder);
}

#[test]
fn the_names_of_secrets_that_stay_are_told_as_they_are_seen() {
    let left = ["A", "B\u{202e}"].map(|it| (it.to_owned(), SecretError::Locked));
    let told = not_deleted(left.into());
    assert!(
        told.starts_with("Not removed: these secrets A, B\u{fffd} are still"),
        "{told}"
    );
}

#[gpui::test]
fn one_whose_file_is_wrong_can_be_removed(cx: &mut TestAppContext) {
    let mut page = Page::new("connectors-page-wrong-gone", &[program("github", &[])], cx);
    let id = page.kept.all().remove(0).0;
    fs::write(page.kept.file(&id), "name = 3").unwrap();
    click("agents-connectors", page.cx);
    page.remove();
    assert_eq!(page.names(), Vec::<String>::new());
    assert!(page.memory.asked().is_empty() && page.problem().is_empty());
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
    let is_right = |tab: &AgentsTab, _: &_| tab.connectors.list.kept.as_ref().unwrap()[0].1.is_ok();
    assert!(page.tab.read_with(page.cx, is_right));
    remove_machine(&page.folder);
}
