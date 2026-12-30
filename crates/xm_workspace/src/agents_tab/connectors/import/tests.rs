use std::fs;

use gpui::TestAppContext;
use xm_project::agent_in_file;

use super::super::tests::{Page, program};
use super::*;
use crate::agent_chat::{ADDRESS_SECRET, secret_names, secret_owner, secrets_saved_for};
use crate::agents::tests::remove_machine;
use crate::agents_tab::import::NOT_YET;
use crate::agents_tab::tests::{click, write};
use crate::connector_tab::tests::wrong;
use crate::secrets::Secrets;

const TAKE: &str = "connectors-import-take";

impl Page<'_> {
    /// Shows a file with these `servers`, as the user does who chooses it.
    fn show(&mut self, servers: &str) -> PathBuf {
        let file = self.folder.join("servers.json");
        fs::write(&file, format!(r#"{{"mcpServers": {servers}}}"#)).unwrap();
        self.show_file(&file);
        file
    }

    fn show_file(&mut self, file: &std::path::Path) {
        let file = file.to_path_buf();
        self.cx.dispatch_action(crate::OpenConnectors);
        self.cx.run_until_parked();
        let show = |tab: &mut AgentsTab, window: &mut Window, cx: &mut Context<_>| {
            tab.show_connectors_of(file, window, cx);
        };
        self.tab.update_in(self.cx, show);
        self.cx.run_until_parked();
        self.cx.executor().advance_clock(NOT_YET);
    }

    /// Slowly enough for each thing to be seen.
    fn slowly(&mut self, keys: &str) {
        for key in keys.split(' ') {
            self.cx.executor().advance_clock(NOT_YET);
            self.cx.simulate_keystrokes(key);
            self.cx.run_until_parked();
        }
        self.cx.executor().advance_clock(NOT_YET);
    }

    fn from<T>(&mut self, read: impl FnOnce(&FromFile) -> T) -> Option<T> {
        let read = |tab: &AgentsTab, _: &_| tab.connectors.from_file.as_ref().map(read);
        self.tab.read_with(self.cx, read)
    }

    fn ticked(&mut self) -> Vec<usize> {
        self.from(|it| it.ticked.iter().copied().collect()).unwrap()
    }

    fn done(&mut self, index: usize) -> Option<Result<(), String>> {
        self.from(|it| it.done.get(&index).cloned()).unwrap()
    }

    fn value(&mut self, at: usize, name: &str) -> Option<String> {
        let (id, its) = self.kept.all().remove(at);
        let (owner, its) = (secret_owner(&id), secrets_saved_for(&its.unwrap()));
        let read = self
            .cx
            .update(|_, cx| Secrets::read(&owner, name, &its, cx));
        let read = self.cx.executor().block_test(read);
        read.ok().map(|it| it.expose().to_owned())
    }
}

#[gpui::test]
fn those_that_are_ticked_become_connectors_and_their_secrets_go_to_the_keychain(
    cx: &mut TestAppContext,
) {
    let mut page = Page::new("connectors-import", &[], cx);
    // Whatever starts it leaves a file.
    let mine = page.folder.join("mine");
    crate::agents::tests::write_program(&mine, "echo > \"$0.run\"");
    let file = page.show(&format!(
        r#"{{
            "mine": {{"command": "{}", "env": {{"TOKEN": "hush", "LOG": "1"}}, "cwd": "/"}},
            "mail": {{"type": "http", "url": "https://a.example/mcp", "headers": {{"X-Key": "hush"}}}},
            "other": {{"command": "npx"}}
        }}"#,
        mine.display()
    ));
    let text = fs::read_to_string(&file).unwrap();
    for shown in ["0-name", "0-line-0", "stays", "folder-0"] {
        let shown: &'static str = format!("connectors-import-{shown}").leak();
        assert_eq!(
            page.is_drawn(shown),
            shown != "connectors-import-folder-0",
            "{shown}"
        );
    }
    for shown in [
        "0-variables",
        "0-secrets-names",
        "0-unknown-names",
        "1-address",
    ] {
        assert!(
            page.is_drawn(format!("agents-import-connectors-{shown}").leak()),
            "{shown}"
        );
    }
    // Nothing is ticked by itself, and without a tick nothing is made.
    click(TAKE, page.cx);
    assert!(page.ticked().is_empty() && page.names().is_empty());

    click("connectors-import-0", page.cx);
    click("connectors-import-1", page.cx);
    assert!(page.names().is_empty() && page.memory.entries().is_empty());
    click(TAKE, page.cx);
    assert_eq!(page.names(), ["mine", "mail"]);
    assert_eq!(
        (page.done(0), page.done(1), page.done(2)),
        (Some(Ok(())), Some(Ok(())), None)
    );
    let all: Vec<_> = page
        .kept
        .all()
        .into_iter()
        .map(|it| it.1.unwrap())
        .collect();
    for its in &all {
        assert_eq!(its.agents, [agent_in_file("acme", "one")].into());
        assert!(its.half_saved.is_empty() && its.folder.is_none());
    }
    assert_eq!(secret_names(&all[0]), ["TOKEN"]);
    assert_eq!(page.value(0, "TOKEN").as_deref(), Some("hush"));
    assert_eq!(page.value(1, "X-Key").as_deref(), Some("hush"));
    for (id, _) in page.kept.all() {
        assert!(
            !fs::read_to_string(page.kept.file(&id))
                .unwrap()
                .contains("hush")
        );
    }
    // Once more it is not another, nothing was started, and the file is as it was.
    let tick = |tab: &mut AgentsTab, cx: &mut Context<_>| tab.tick_server(0, cx);
    page.tab.update(page.cx, tick);
    assert!(page.ticked().is_empty());
    assert!(!page.folder.join("mine.run").exists());
    assert_eq!(fs::read_to_string(&file).unwrap(), text);

    // What becomes of the file later is nothing to them, and they are in the list.
    fs::write(&file, "").unwrap();
    click("connectors-import-close", page.cx);
    assert_eq!(page.listed(), ["mine", "mail"]);
    assert_eq!(page.kept.all()[0].1.as_ref(), Ok(&all[0]));
    remove_machine(&page.folder);
}

#[gpui::test]
fn one_that_cannot_be_taken_as_it_is_says_why_and_has_no_tick(cx: &mut TestAppContext) {
    let mut page = Page::new("connectors-import-not", &[program("git-hub", &[])], cx);
    page.show(
        r#"{
            "Git_Hub": {"command": "a"},
            "a-b": {"command": "a", "args": ["X:${A}"], "env": {"A": "1"}},
            "a_b": {"command": "a"},
            "fill": {"command": "${HOME}/a"},
            "wrong": {}
        }"#,
    );
    let why = |page: &mut Page, index| {
        let kept = page
            .tab
            .read_with(page.cx, |it, _| it.connectors.list.kept.clone().unwrap());
        page.from(|it| it.why_not(index, &kept)).unwrap()
    };
    assert_eq!(
        why(&mut page, 0).unwrap(),
        "there is a connector called git-hub already"
    );
    assert_eq!(why(&mut page, 1), None);
    assert!(why(&mut page, 2).unwrap().contains("this name too"));
    assert!(why(&mut page, 3).unwrap().contains("${HOME}"));
    for (at, has_tick) in [(0, false), (1, true), (2, false), (3, false), (4, false)] {
        let tick: &'static str = format!("connectors-import-{at}").leak();
        assert_eq!(page.is_drawn(tick), has_tick, "{at}");
        page.tab.update(page.cx, |tab, cx| tab.tick_server(at, cx));
    }
    assert!(page.is_drawn("connectors-import-0-why-not"));
    assert!(page.is_drawn("connectors-import-4-refused"));
    assert!(page.is_drawn("agents-import-connectors-1-stay-names"));
    assert!(!page.is_drawn("agents-import-connectors-2-stay"));
    assert_eq!(page.ticked(), [1]);
    remove_machine(&page.folder);
}

#[gpui::test]
fn what_the_keychain_refuses_is_not_imported_and_can_be_tried_again(cx: &mut TestAppContext) {
    let mut page = Page::new("connectors-import-refused", &[], cx);
    page.show(r#"{"one": {"command": "a", "env": {"TOKEN": "hush"}}, "two": {"command": "a"}}"#);
    click("connectors-import-0", page.cx);
    click("connectors-import-1", page.cx);
    page.memory.refuse("/TOKEN", "write password failed: -128");
    click(TAKE, page.cx);
    assert!(
        page.done(0)
            .unwrap()
            .unwrap_err()
            .contains("did not allow it")
    );
    assert!(page.is_drawn("connectors-import-0-not-done"));
    assert_eq!(page.names(), ["two"]);
    page.memory.refuse("/none", "");
    let waits = page.memory.ignore("/TOKEN");
    click("connectors-import-0", page.cx);
    click(TAKE, page.cx);
    // While the system asks, nothing else can be ticked or taken, and the user is told.
    page.cx.executor().advance_clock(MOMENT);
    page.cx.run_until_parked();
    assert_eq!(
        page.from(|it| (it.is_busy, it.is_asking)),
        Some((true, true))
    );
    page.tab.update(page.cx, |tab, cx| tab.tick_server(0, cx));
    assert!(page.ticked().is_empty());
    // It is made also if the page is closed meanwhile.
    click("connectors-import-close", page.cx);
    // What becomes of it is not told of another file.
    page.show(r#"{"three": {"command": "a"}}"#);
    drop(waits);
    page.cx.run_until_parked();
    assert_eq!(
        page.tab.read_with(page.cx, |it, _| it.problem.clone()),
        None
    );
    assert_eq!(page.names(), ["two", "one"]);
    assert_eq!(page.value(1, "TOKEN").as_deref(), Some("hush"));
    assert_eq!(page.done(0), None);
    assert_eq!(page.listed(), ["two", "one"]);

    // One that is not made then is told in the tab.
    page.show(r#"{"four": {"command": "a", "env": {"TOKEN": "hush"}}}"#);
    let waits = page.memory.ignore("/TOKEN");
    click("connectors-import-0", page.cx);
    click(TAKE, page.cx);
    page.slowly("escape");
    page.memory.refuse("/TOKEN", "write password failed: -128");
    drop(waits);
    page.cx.run_until_parked();
    let told = page.tab.read_with(page.cx, |it, _| it.problem.clone());
    assert!(
        told.unwrap()
            .starts_with("four was not imported: TOKEN was not kept")
    );
    assert_eq!(page.names(), ["two", "one"]);
    remove_machine(&page.folder);
}

#[gpui::test]
fn the_keys_tick_nothing_whose_end_was_not_in_the_page(cx: &mut TestAppContext) {
    let mut page = Page::new("connectors-import-long", &[], cx);
    let args = vec![r#""a""#; 200].join(",");
    page.show(&format!(
        r#"{{"long": {{"command": "a", "args": [{args}, "; what is below"]}}, "b": {{"command": "b"}}}}"#
    ));
    page.slowly("down space enter");
    assert!(page.ticked().is_empty() && page.names().is_empty());
    let mut count = 1;
    while page.ticked().is_empty() {
        page.slowly("space");
        count += 1;
        assert!(count < 50);
    }
    assert!(count > 3, "{count}");
    // Nor at once after it came there.
    page.slowly("down space");
    assert_eq!(page.ticked(), [0, 1]);
    page.slowly("space");
    page.cx.simulate_keystrokes("up");
    page.cx.run_until_parked();
    page.cx.simulate_keystrokes("down");
    page.cx.run_until_parked();
    page.cx.simulate_keystrokes("space");
    assert_eq!(page.ticked(), [0]);
    remove_machine(&page.folder);
}

#[gpui::test]
fn those_of_a_project_are_for_its_folder_unless_the_user_says_otherwise(cx: &mut TestAppContext) {
    let mut page = Page::new("connectors-import-folder", &[], cx);
    let project = page.folder.join("project");
    fs::create_dir_all(&project).unwrap();
    let file = project.join(".mcp.json");
    fs::write(
        &file,
        r#"{"mcpServers": {"a": {"command": "a"}, "b": {"command": "a"}}}"#,
    )
    .unwrap();
    page.show_file(&file);
    let its = page.from(|it| it.folder.clone()).unwrap();
    assert!(its.as_ref().is_some_and(|it| it.ends_with("project")));
    // With the keyboard: the Enter that chose the file is not for this page.
    page.slowly("down space enter");
    assert_eq!(page.names(), ["a"]);
    click("connectors-import-folder-0", page.cx);
    page.slowly("down space");
    click(TAKE, page.cx);
    let folders = page.kept.all().into_iter().map(|it| it.1.unwrap().folder);
    assert_eq!(folders.collect::<Vec<_>>(), [its, None]);
    page.cx.simulate_keystrokes("escape");
    assert!(page.from(|_| ()).is_none() && page.is_drawn("agents-connector-1"));
    remove_machine(&page.folder);
}

#[gpui::test]
fn a_file_that_is_no_list_says_so_and_the_dialog_is_asked_for_first(cx: &mut TestAppContext) {
    let mut page = Page::new("connectors-import-wrong", &[], cx);
    let file = page.folder.join("wrong.json");
    fs::write(&file, "hush").unwrap();
    page.show_file(&file);
    assert!(page.is_drawn("connectors-import-problem"));
    page.cx.simulate_keystrokes("escape");
    // Tab goes to both buttons and back. Nothing is read before a file was chosen.
    page.cx.simulate_keystrokes("tab tab");
    let focused = |tab: &mut AgentsTab, window: &mut Window, _: &mut Context<_>| {
        let part = &tab.connectors;
        let [new, import] = &part.buttons;
        [&part.list.focus, new, import].map(|it| it.is_focused(window))
    };
    assert_eq!(page.tab.update_in(page.cx, focused), [false, false, true]);
    page.cx.simulate_keystrokes("shift-tab");
    assert_eq!(page.tab.update_in(page.cx, focused), [false, true, false]);
    // A file that comes once the user went elsewhere is not shown.
    page.tab
        .update(page.cx, |tab, _| tab.connectors.list.is_open = false);
    let show = |tab: &mut AgentsTab, window: &mut Window, cx: &mut Context<_>| {
        tab.show_connectors_of(file, window, cx);
    };
    page.tab.update_in(page.cx, show);
    assert!(page.from(|_| ()).is_none());
    remove_machine(&page.folder);
}

#[gpui::test]
fn one_that_needs_the_user_is_opened_in_the_form_with_what_there_is(cx: &mut TestAppContext) {
    let mut page = Page::new("connectors-import-form", &[program("taken", &[])], cx);
    page.show(
        r#"{
            "taken": {
                "command": "npx", "args": ["${HOST}/a", "Authorization:${AUTH}"],
                "env": {"AUTH": "${AUTH}", "TOKEN": "${TOKEN}", "API_KEY": "hush", "LOG": "1"}
            },
            "lines": {"command": "a", "args": ["b\nc"]},
            "address": {"type": "sse", "url": "https://a.example/?api_key=hush"},
            "unseen": {"command": "a", "env": {"NODE_OPTIONS": "-r ./x --token=hush"}}
        }"#,
    );
    let open: &str = "connectors-import-0-open";
    assert!(page.is_drawn(open) && page.is_drawn("connectors-import-2-open"));
    // A line break in an argument would be another argument there.
    assert!(!page.is_drawn("connectors-import-1-open") && page.is_drawn("connectors-import-1"));
    page.slowly("down o");
    let form = page.form();
    assert!(page.is_drawn("connector-draft") && page.names() == ["taken"]);
    assert_eq!(page.names(), ["taken"]);
    let save = |page: &mut Page| {
        click("connector-save", page.cx);
        wrong(&form, page.cx)
    };
    // Each thing is asked for, and none is guessed.
    write("connector-field-Name", "mine", page.cx);
    assert!(save(&mut page).contains("TOKEN has no value"));
    // In their order in the file: API_KEY, TOKEN.
    click("connector-secret-1-value", page.cx);
    page.cx.simulate_input("typed");
    assert!(save(&mut page).contains("in place of ${HOST}"));
    write(
        "connector-field-Args",
        "here/a\nAuthorization:${AUTH}",
        page.cx,
    );
    assert!(save(&mut page).contains("in place of ${AUTH}"));
    write("connector-field-Env", "AUTH=me\nLOG=1", page.cx);
    assert_eq!(save(&mut page), "");
    assert_eq!(page.names(), ["taken", "mine"]);
    let its = page.kept.all().remove(1).1.unwrap();
    let Server::Program { args, .. } = &its.server else {
        panic!("it is a program")
    };
    assert_eq!(args, &["here/a", "Authorization:${AUTH}"]);
    assert_eq!(its.agents, [agent_in_file("acme", "one")].into());
    assert_eq!(page.value(1, "API_KEY").as_deref(), Some("hush"));
    assert_eq!(page.value(1, "TOKEN").as_deref(), Some("typed"));

    // The older kind stays what it is, and an address that is a secret is one there.
    let open = |tab: &mut AgentsTab, window: &mut Window, cx: &mut Context<_>| {
        tab.open_in_form(2, window, cx);
    };
    page.tab.update_in(page.cx, open);
    let form = page.form();
    assert_eq!(wrong(&form, page.cx), "");
    click("connector-save", page.cx);
    let its = page.kept.all().remove(2).1.unwrap();
    assert!(matches!(&its.server, Server::Sse(it) if it.url.is_none()));
    let whole = "https://a.example/?api_key=hush";
    assert_eq!(page.value(2, ADDRESS_SECRET).as_deref(), Some(whole));

    // One with something that was not shown says so in the form too, and can be kept there.
    assert!(!page.is_drawn("connectors-import-3"));
    let open = |tab: &mut AgentsTab, window: &mut Window, cx: &mut Context<_>| {
        tab.open_in_form(3, window, cx);
    };
    page.tab.update_in(page.cx, open);
    assert!(page.is_drawn("connector-draft"));
    page.form();
    click("connector-save", page.cx);
    let whole = "-r ./x --token=hush";
    assert_eq!(page.value(3, "NODE_OPTIONS").as_deref(), Some(whole));
    remove_machine(&page.folder);
}
