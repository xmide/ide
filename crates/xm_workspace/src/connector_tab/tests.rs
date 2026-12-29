use std::fs;

use gpui::TestAppContext;
use xm_project::{Server, agent_in_file};

use super::*;
use crate::CloseActiveTab;
use crate::agent_chat::{secret_names, secret_owner};
use crate::agents::tests::{agent, wait_for_the_look, write_program};
use crate::agents_tab::connectors::tests::{Page, address, program};
use crate::agents_tab::tests::{click, write};
use crate::secrets::Secrets;

const NAME: &str = "connector-field-Name";
const SAVE: &str = "connector-save";
const AGENT: &str = "connector-agent-acme/one";

impl Page<'_> {
    /// Opens the form of the first in the list.
    pub(crate) fn edit(&mut self) -> Entity<ConnectorTab> {
        if self.cx.debug_bounds("agents-connector-0-edit").is_none() {
            click("agents-connectors", self.cx);
        }
        click("agents-connector-0-edit", self.cx);
        self.form()
    }

    /// The form that was opened last.
    pub(crate) fn form(&mut self) -> Entity<ConnectorTab> {
        self.cx.run_until_parked();
        self.workspace().read_with(self.cx, |it, _| {
            let tabs = &it.connector_tabs;
            tabs.last().unwrap().upgrade().unwrap()
        })
    }

    pub(crate) fn workspace(&mut self) -> Entity<Workspace> {
        let workspace = |tab: &crate::agents_tab::AgentsTab, _: &App| tab.workspace.upgrade();
        self.tab.read_with(self.cx, workspace).unwrap()
    }

    /// How many forms are open.
    fn forms(&mut self) -> usize {
        self.workspace().read_with(self.cx, |it, _| {
            let tabs = it.connector_tabs.iter();
            tabs.filter(|it| it.upgrade().is_some()).count()
        })
    }

    /// Presses what has the keyboard with `key`, which counts as it goes up.
    pub(crate) fn press(&mut self, key: &str) {
        self.cx.simulate_keystrokes(key);
        let keystroke = gpui::Keystroke::parse(key).unwrap();
        self.cx.simulate_event(gpui::KeyUpEvent { keystroke });
        self.cx.run_until_parked();
    }

    pub(crate) fn first(&self) -> Connector {
        self.kept.all().remove(0).1.unwrap()
    }
}

/// What it says is wrong, or was not done.
pub(crate) fn wrong(form: &Entity<ConnectorTab>, cx: &mut gpui::VisualTestContext) -> String {
    form.read_with(cx, |it, _| it.problem.clone())
        .unwrap_or_default()
}

fn is_modified(form: &Entity<ConnectorTab>, cx: &mut gpui::VisualTestContext) -> bool {
    form.read_with(cx, |it, cx| it.data.read(cx).is_modified())
}

#[gpui::test]
fn who_has_one_and_where_is_changed_and_its_secrets_stay(cx: &mut TestAppContext) {
    let mut page = Page::new("connector-form", &[program("github", &["TOKEN"])], cx);
    let form = page.edit();
    assert_eq!(form, page.edit(), "it is open already");
    let said = form.read_with(page.cx, |it, cx| it.said(cx));
    let expected = [
        "With each new chat in every folder, one will start the program npx. It can do all that you \
         can on this computer.",
        "Each of these agents gets the secret TOKEN, and so do the programs that it runs. An \
         agent can show a secret in what it writes.",
    ];
    assert_eq!(said, expected);
    assert!(!is_modified(&form, page.cx));

    write(NAME, "hub", page.cx);
    click(AGENT, page.cx);
    let said = form.read_with(page.cx, |it, cx| it.said(cx));
    assert_eq!(said, ["No agent has it: tick those that should."]);
    // The folder without the link that leads to it, as chats have it.
    let (site, link) = (page.folder.join("site"), page.folder.join("link"));
    fs::create_dir(&site).unwrap();
    std::os::unix::fs::symlink(&site, &link).unwrap();
    form.update(page.cx, |it, cx| {
        it.take_folder(page.folder.join("none"), cx)
    });
    page.cx.run_until_parked();
    assert!(wrong(&form, page.cx).starts_with("That folder cannot be used"));
    form.update(page.cx, |it, cx| it.take_folder(link, cx));
    page.cx.run_until_parked();
    let site = site.canonicalize().unwrap();
    // It is there to go back to while the form is open.
    click("connector-folder-0", page.cx);
    assert_eq!(
        form.read_with(page.cx, |it, _| it.form.folder.clone()),
        None
    );
    form.update(page.cx, |it, cx| it.take_folder(site.clone(), cx));
    page.cx.run_until_parked();
    assert!(is_modified(&form, page.cx));
    assert_eq!(
        page.first().name,
        "github",
        "nothing is written before it is saved"
    );
    click(SAVE, page.cx);
    assert_eq!(
        (wrong(&form, page.cx), is_modified(&form, page.cx)),
        (String::new(), false)
    );
    let mut expected = program("hub", &["TOKEN"]);
    // The one that xmide does not have now stays.
    expected.agents.retain(|it| it.starts_with("gone/"));
    expected.folder = Some(site);
    assert_eq!(page.first(), expected);
    assert_eq!(
        form.read_with(page.cx, |it, _| it.title()),
        "Connector: hub"
    );
    assert!(page.memory.asked().is_empty());
    // The list has it as it is now.
    let listed = page.listed();
    assert_eq!(listed, ["hub"]);
    crate::agents::tests::remove_machine(&page.folder);
}

#[gpui::test]
fn what_cannot_be_saved_says_why_and_stays(cx: &mut TestAppContext) {
    let all = [
        program("github", &[]),
        address("mail", Some("https://example.com")),
    ];
    let mut page = Page::new("connector-form-refused", &all, cx);
    let form = page.edit();
    for (name, why) in [
        ("two words", "its name is to be of letters"),
        ("MAIL", "another one is called mail"),
    ] {
        write(NAME, name, page.cx);
        click(SAVE, page.cx);
        assert!(
            wrong(&form, page.cx).contains(why),
            "{}",
            wrong(&form, page.cx)
        );
        assert!(page.is_drawn("connector-problem") && is_modified(&form, page.cx));
    }
    assert_eq!(page.names(), ["github", "mail"]);
    // Closing it asks, and what cannot be saved is not lost.
    page.cx.dispatch_action(CloseActiveTab);
    page.cx.simulate_prompt_answer("Save");
    page.cx.run_until_parked();
    assert_eq!(page.forms(), 1);
    write(NAME, "hub", page.cx);
    page.cx.dispatch_action(CloseActiveTab);
    page.cx.simulate_prompt_answer("Save");
    page.cx.run_until_parked();
    drop(form);
    page.cx.run_until_parked();
    assert_eq!(
        (page.names(), page.forms()),
        (vec!["hub".into(), "mail".into()], 0)
    );
    crate::agents::tests::remove_machine(&page.folder);
}

#[gpui::test]
fn what_another_window_changed_is_taken_or_told(cx: &mut TestAppContext) {
    let mut page = Page::new("connector-form-others", &[program("github", &[])], cx);
    let form = page.edit();
    let id = page.kept.all().remove(0).0;
    let change = |page: &mut Page, name: &str| {
        page.kept
            .write(&id, &page.first(), &program(name, &[]))
            .unwrap();
        page.cx.update(|_, cx| cx.set_global(ConnectorsChanged));
        page.cx.run_until_parked();
    };
    let name =
        |page: &mut Page| form.read_with(page.cx, |it, _| it.form.text(Part::Name).to_owned());
    change(&mut page, "hub");
    assert_eq!(name(&mut page), "hub");
    assert!(!is_modified(&form, page.cx) && !page.is_drawn("connector-news"));

    write(NAME, "mine", page.cx);
    change(&mut page, "theirs");
    assert_eq!(name(&mut page), "mine");
    assert!(page.is_drawn("connector-news"));
    // Nothing goes over it.
    page.cx.dispatch_action(crate::Save);
    page.cx.run_until_parked();
    assert_eq!(page.names(), ["theirs"]);
    click("connector-load", page.cx);
    assert_eq!(name(&mut page), "theirs");
    assert!(!is_modified(&form, page.cx));
    write(NAME, "mine", page.cx);
    click(SAVE, page.cx);
    assert_eq!(page.names(), ["mine"]);

    fs::remove_file(page.kept.file(&id)).unwrap();
    page.cx.update(|_, cx| cx.set_global(ConnectorsChanged));
    page.cx.run_until_parked();
    let news = form.read_with(page.cx, |it, _| matches!(it.news, Some(News::Wrong(_))));
    assert!(news);
    page.cx.dispatch_action(crate::Save);
    page.cx.run_until_parked();
    assert!(page.names().is_empty());
    crate::agents::tests::remove_machine(&page.folder);
}

#[gpui::test]
fn what_was_changed_by_hand_is_seen_on_coming_back(cx: &mut TestAppContext) {
    let mut page = Page::new("connector-form-by-hand", &[program("github", &[])], cx);
    let form = page.edit();
    let id = page.kept.all().remove(0).0;
    let file = page.kept.file(&id);
    let text = fs::read_to_string(&file).unwrap();
    let name =
        |page: &mut Page| form.read_with(page.cx, |it, _| it.form.text(Part::Name).to_owned());
    let news = |page: &mut Page| form.read_with(page.cx, |it, _| it.news.is_some());
    // Nobody tells that the file is another.
    let come_back = |page: &mut Page, text: &str| {
        fs::write(&file, text).unwrap();
        page.cx.dispatch_action(crate::OpenConnectors);
        page.cx.run_until_parked();
        let open = |it: &mut Workspace, window: &mut Window, cx: &mut Context<_>| {
            it.show_tab(form.entity_id(), window, cx);
        };
        page.workspace().update_in(page.cx, open);
        page.cx.run_until_parked();
    };
    come_back(&mut page, "wrong");
    assert!(news(&mut page));
    // It is mended, and can be saved again.
    come_back(&mut page, &text.replace("github", "hub"));
    assert_eq!((name(&mut page), news(&mut page)), ("hub".into(), false));

    // Changed while the form has the keyboard, it is noticed as it is saved. The button is another
    // one then, and the keyboard is not lost with it.
    write(NAME, "mine", page.cx);
    fs::write(&file, text.replace("github", "theirs")).unwrap();
    page.cx.simulate_keystrokes("shift-tab");
    page.press("enter");
    assert_eq!(
        (page.names(), news(&mut page)),
        (vec!["theirs".into()], true)
    );
    page.cx.simulate_keystrokes("end");
    page.cx.simulate_input("2");
    assert_eq!(name(&mut page), "mine2");
    crate::agents::tests::remove_machine(&page.folder);
}

#[gpui::test]
fn one_that_is_not_on_this_computer_can_be_ticked_again(cx: &mut TestAppContext) {
    let mut one = program("github", &[]);
    one.agents = [agent_in_file("acme", "two")].into();
    let mut page = Page::new("connector-form-absent", &[one], cx);
    let agents = page.tab.read_with(page.cx, |tab, _| tab.agents.clone());
    agents.update(page.cx, |it, cx| {
        let mut two = agent("acme", "two");
        two.name = "two\u{202e}".into();
        it.register(two, cx);
    });
    wait_for_the_look(&agents, page.cx);
    let form = page.edit();
    let its = |page: &mut Page| {
        form.read_with(page.cx, |it, cx| {
            let all = it.agents(cx).into_iter();
            let all = all.map(|(id, name)| (it.form.agents.contains(&id), name));
            all.collect::<Vec<_>>()
        })
    };
    let two = crate::agents::shown_name("two\u{202e}");
    assert!(!two.contains('\u{202e}'));
    let expected = |is_ticked| vec![(false, "one".to_owned()), (is_ticked, two.clone())];
    assert_eq!(its(&mut page), expected(true));
    for is_ticked in [false, true] {
        click("connector-agent-acme/two", page.cx);
        assert_eq!(its(&mut page), expected(is_ticked));
    }
    crate::agents::tests::remove_machine(&page.folder);
}

#[gpui::test]
fn the_form_is_gone_through_with_the_keyboard(cx: &mut TestAppContext) {
    let mut page = Page::new("connector-form-keys", &[program("github", &[])], cx);
    click("agents-connectors", page.cx);
    page.cx.simulate_keystrokes("enter");
    let form = page.form();
    // The name has the keyboard. Then come the program with its arguments and
    // variables, the secrets, the agents, the folders, and the button.
    page.cx.simulate_keystrokes("end");
    page.cx.simulate_input("2");
    let ticked = |page: &mut Page| form.read_with(page.cx, |it, _| it.form.agents.len());
    assert_eq!(ticked(&mut page), 2);
    page.cx.simulate_keystrokes("tab tab tab tab tab");
    page.press("space");
    assert_eq!(ticked(&mut page), 1);
    page.cx.simulate_keystrokes("shift-tab tab tab tab tab");
    page.press("enter");
    let now = page.first();
    assert_eq!((&*now.name, now.agents.len()), ("github2", 1));
    assert!(matches!(now.server, Server::Program { .. }));
    crate::agents::tests::remove_machine(&page.folder);
}

/// The fields of a connector, a line for each.
fn fill(page: &mut Page, fields: &[(&'static str, &str)]) {
    for (field, text) in fields {
        write(field, text, page.cx);
    }
}

#[gpui::test]
fn a_new_one_is_for_the_agents_there_are_until_it_is_saved(cx: &mut TestAppContext) {
    let mut page = Page::new("connector-new", &[], cx);
    page.cx.dispatch_action(crate::OpenConnectors);
    page.cx.run_until_parked();
    click("agents-connector-new", page.cx);
    let form = page.form();
    assert_eq!(form.read_with(page.cx, |it, _| it.title()), "New Connector");
    // Nothing was done in it yet, so nothing is asked when it is closed.
    assert!(!is_modified(&form, page.cx));
    // Found while the form is open: it is seen there before it is saved.
    let agents = page.tab.read_with(page.cx, |tab, _| tab.agents.clone());
    let comes = |page: &mut Page, id: &str| {
        write_program(&page.folder.join(id), "echo 1.0.0");
        agents.update(page.cx, |it, cx| it.register(agent("acme", id), cx));
        wait_for_the_look(&agents, page.cx);
        page.cx.run_until_parked();
    };
    comes(&mut page, "two");
    fill(
        &mut page,
        &[
            (NAME, "github"),
            ("connector-field-Command", "npx"),
            ("connector-field-Args", "-y\n server-github \n\n--read only"),
            ("connector-field-Env", "LOG = 1\nWHERE=a=b"),
        ],
    );
    let said = form.read_with(page.cx, |it, cx| it.said(cx));
    let expected = "With each new chat in every folder, one and two will start the program npx. It \
                    can do all that you can on this computer.";
    assert_eq!(said, [expected]);
    click(SAVE, page.cx);
    assert_eq!(wrong(&form, page.cx), "");
    let mut expected = program("github", &[]);
    expected.agents = [agent_in_file("acme", "one"), agent_in_file("acme", "two")].into();
    if let Server::Program { args, env, .. } = &mut expected.server {
        *args = ["-y", "server-github", "--read only"]
            .map(Into::into)
            .into();
        *env = [("LOG", "1"), ("WHERE", "a=b")]
            .map(|(a, b)| (a.into(), b.into()))
            .into();
    }
    assert_eq!(page.first(), expected);
    // Later it is for the user to say.
    comes(&mut page, "three");
    assert!(!is_modified(&form, page.cx));
    assert_eq!(form.read_with(page.cx, |it, _| it.form.agents.len()), 2);
    // Saved again it is the same one.
    write(NAME, "hub", page.cx);
    click(SAVE, page.cx);
    assert_eq!(page.names(), ["hub"]);
    crate::agents::tests::remove_machine(&page.folder);
}

#[gpui::test]
fn a_new_one_can_be_an_address(cx: &mut TestAppContext) {
    let mut page = Page::new("connector-new-address", &[], cx);
    click("agents-connectors", page.cx);
    click("agents-connector-new", page.cx);
    let form = page.form();
    click("connector-kind-Http", page.cx);
    fill(
        &mut page,
        &[(NAME, "mail"), ("connector-field-Url", "ftp://example.com")],
    );
    click(SAVE, page.cx);
    assert!(wrong(&form, page.cx).contains("its address is not one that starts with"));
    write("connector-field-Url", " https://example.com/mcp ", page.cx);
    click(SAVE, page.cx);
    let url = match page.first().server {
        Server::Http(it) => it.url,
        _ => None,
    };
    assert_eq!(url.as_deref(), Some("https://example.com/mcp"));
    // What it is stays from then on.
    page.cx.run_until_parked();
    let is_there = form.read_with(page.cx, |it, _| it.kept.is_some());
    assert!(is_there);
    crate::agents::tests::remove_machine(&page.folder);
}

#[gpui::test]
fn what_looks_like_a_secret_is_not_written_nor_shown(cx: &mut TestAppContext) {
    let mut page = Page::new("connector-new-secret", &[], cx);
    click("agents-connectors", page.cx);
    click("agents-connector-new", page.cx);
    let form = page.form();
    fill(
        &mut page,
        &[(NAME, "github"), ("connector-field-Command", "npx")],
    );
    for (field, text) in [
        ("connector-field-Env", "MY_TOKEN=hush"),
        ("connector-field-Env", "hush"),
        ("connector-field-Env", "A=hush\nA=hush"),
        ("connector-field-Args", "--token=hush"),
        ("connector-field-Command", "npx hush"),
    ] {
        let before = form.read_with(page.cx, |it, _| it.form.texts.clone());
        write(field, text, page.cx);
        click(SAVE, page.cx);
        let why = wrong(&form, page.cx);
        assert!(
            why.starts_with("Not saved: ") && !why.contains("hush"),
            "{why}"
        );
        for (part, text) in before {
            let field = match part {
                Part::Env => "connector-field-Env",
                Part::Args => "connector-field-Args",
                Part::Command => "connector-field-Command",
                Part::Name | Part::Url => continue,
            };
            write(field, &text, page.cx);
        }
    }
    assert!(page.names().is_empty());
    crate::agents::tests::remove_machine(&page.folder);
}

#[test]
fn a_form_has_all_of_one_or_none_of_it() {
    let with = |its: &[&str]| {
        let mut it = program("github", &["TOKEN"]);
        if let Server::Program { args, .. } = &mut it.server {
            *args = its.iter().map(ToString::to_string).collect();
        }
        it
    };
    assert!(Form::can_have(&with(&["-y", "a b", "--sort=x"])));
    assert!(Form::can_have(&address(
        "mail",
        Some("https://example.com")
    )));
    assert!(Form::can_have(&address("mail", None)));
    for args in [&["a\nb"][..], &[""], &[" a"]] {
        assert!(!Form::can_have(&with(args)), "{args:?}");
    }
}

#[gpui::test]
fn one_that_no_form_can_have_is_opened_in_its_file(cx: &mut TestAppContext) {
    let mut one = program("github", &[]);
    if let Server::Program { args, .. } = &mut one.server {
        *args = vec!["a\nb".into()];
    }
    let mut page = Page::new("connector-lines", &[one], cx);
    click("agents-connectors", page.cx);
    assert!(!page.is_drawn("agents-connector-0-edit"));
    click("agents-connector-0-open", page.cx);
    let file = page.kept.file(&page.kept.all()[0].0);
    let opened = page.workspace().read_with(page.cx, |it, _| {
        let files = it.open_files.iter();
        files.map(|it| it.path.clone()).collect::<Vec<_>>()
    });
    assert_eq!((opened, page.forms()), (vec![file], 0));
    crate::agents::tests::remove_machine(&page.folder);
}

const VALUE: &str = "connector-secret-0-value";

/// What the keychain has of the first connector.
fn secret(page: &mut Page, name: &str) -> Option<String> {
    let owner = secret_owner(&page.kept.all().remove(0).0);
    let read = page.cx.update(|_, cx| Secrets::read(&owner, name, cx));
    let read = page.cx.executor().block_test(read);
    read.ok().map(|it| it.expose().to_owned())
}

/// The form of the first connector, opened.
fn edit(page: &mut Page) -> Entity<ConnectorTab> {
    click("agents-connectors", page.cx);
    click("agents-connector-0-edit", page.cx);
    page.form()
}

fn type_in(field: &'static str, text: &str, page: &mut Page) {
    click(field, page.cx);
    page.cx.simulate_input(text);
    page.cx.run_until_parked();
}

#[gpui::test]
fn a_secret_goes_to_the_keychain_and_only_its_name_to_the_file(cx: &mut TestAppContext) {
    let mut page = Page::new("connector-secret", &[], cx);
    click("agents-connectors", page.cx);
    click("agents-connector-new", page.cx);
    let form = page.form();
    let fields = [(NAME, "github"), ("connector-field-Command", "npx")];
    fill(&mut page, &fields);
    click("connector-secret-add", page.cx);
    write("connector-secret-0-name", "TOKEN", page.cx);
    click(SAVE, page.cx);
    assert_eq!(wrong(&form, page.cx), "Not saved: TOKEN has no value.");
    type_in(VALUE, "hush 1", &mut page);
    let said = form.read_with(page.cx, |it, cx| it.said(cx));
    assert!(
        said[1].starts_with("Each of these agents gets the secret TOKEN, and so do the programs"),
        "{said:?}"
    );
    click(SAVE, page.cx);
    assert_eq!(
        (wrong(&form, page.cx), is_modified(&form, page.cx)),
        (String::new(), false)
    );
    assert_eq!(secret_names(&page.first()), ["TOKEN"]);
    assert_eq!(page.first().agents.len(), 1);
    assert_eq!(secret(&mut page, "TOKEN").as_deref(), Some("hush 1"));
    let id = page.kept.all().remove(0).0;
    assert!(
        !fs::read_to_string(page.kept.file(&id))
            .unwrap()
            .contains("hush")
    );
    // Nothing has it any more.
    let has = |it: &ConnectorTab| it.secrets.iter().any(|it| it.typed.is_some());
    assert!(!form.read_with(page.cx, |it, _| has(it)));

    // It can be another, or be left as it was.
    click("connector-secret-0-replace", page.cx);
    page.cx.simulate_input("lost");
    page.cx.run_until_parked();
    assert!(is_modified(&form, page.cx));
    click("connector-secret-0-keep", page.cx);
    assert!(!is_modified(&form, page.cx));
    click("connector-secret-0-replace", page.cx);
    page.cx.simulate_input("other");
    page.cx.run_until_parked();
    click(SAVE, page.cx);
    assert_eq!(secret(&mut page, "TOKEN").as_deref(), Some("other"));
    // It goes from both.
    click("connector-secret-0-remove", page.cx);
    assert!(secret(&mut page, "TOKEN").is_some());
    click(SAVE, page.cx);
    assert_eq!(wrong(&form, page.cx), "");
    assert!(page.memory.entries().is_empty() && secret_names(&page.first()).is_empty());
    crate::agents::tests::remove_machine(&page.folder);
}

#[gpui::test]
fn no_agent_has_it_while_its_secrets_are_changed(cx: &mut TestAppContext) {
    let mut one = address("mail", Some("https://a.example/mcp"));
    one.agents = [agent_in_file("acme", "one")].into();
    one.folder = None;
    let mut page = Page::new("connector-secret-between", &[one], cx);
    let form = edit(&mut page);
    write("connector-field-Url", "https://b.example/mcp", page.cx);
    click("connector-secret-0-replace", page.cx);
    page.cx.simulate_input("new");
    let waits = page.memory.ignore("/X-Key");
    click(SAVE, page.cx);
    let between = page.first();
    assert!(between.agents.is_empty());
    assert_eq!(secret_names(&between), ["X-Key"]);
    // The user is told, and nothing is typed that would be lost.
    assert!(!page.is_drawn("connector-asking"));
    page.cx.executor().advance_clock(MOMENT);
    page.cx.run_until_parked();
    assert!(page.is_drawn("connector-asking"));
    type_in(VALUE, "lost", &mut page);
    drop(waits);
    page.cx.run_until_parked();
    assert_eq!(
        (wrong(&form, page.cx), is_modified(&form, page.cx)),
        (String::new(), false)
    );
    let now = page.first();
    let url = match &now.server {
        Server::Http(it) => it.url.as_deref(),
        _ => None,
    };
    assert_eq!((url, now.agents.len()), (Some("https://b.example/mcp"), 1));
    assert_eq!(secret(&mut page, "X-Key").as_deref(), Some("new"));
    crate::agents::tests::remove_machine(&page.folder);
}

#[gpui::test]
fn what_the_keychain_refuses_is_told_with_what_is_left(cx: &mut TestAppContext) {
    let one = program("github", &["A", "B"]);
    let mut page = Page::new("connector-secret-refused", std::slice::from_ref(&one), cx);
    let form = edit(&mut page);
    let refused = "write password failed: -128";
    // Nothing was done: it is all as it was.
    page.memory.refuse("/A", refused);
    click("connector-secret-0-replace", page.cx);
    page.cx.simulate_input("new");
    click("connector-secret-1-remove", page.cx);
    click(SAVE, page.cx);
    let why = "Not saved: A was not kept. The system's keychain did not allow it.";
    assert_eq!(wrong(&form, page.cx), why);
    assert_eq!(page.first(), one);
    assert!(is_modified(&form, page.cx));
    // One was done: nobody is given it, and its file still has the names of both.
    page.memory.refuse("/B", refused);
    click(SAVE, page.cx);
    let why = "Not saved: B was not taken away. The system's keychain did not allow it. No agent is \
               given this connector until you save it again.";
    assert_eq!(wrong(&form, page.cx), why);
    let now = page.first();
    assert!(now.agents.is_empty() && is_modified(&form, page.cx));
    assert_eq!(secret_names(&now), ["A", "B"]);
    // Nothing that was typed is lost by it.
    page.memory.refuse("/none", refused);
    click(SAVE, page.cx);
    assert_eq!(
        (wrong(&form, page.cx), is_modified(&form, page.cx)),
        (String::new(), false)
    );
    let now = page.first();
    assert_eq!(
        (secret_names(&now), now.agents),
        (vec!["A".to_owned()], one.agents)
    );
    assert_eq!(secret(&mut page, "A").as_deref(), Some("new"));
    assert_eq!(page.memory.entries().len(), 1);
    crate::agents::tests::remove_machine(&page.folder);
}

#[gpui::test]
fn a_new_one_whose_secret_is_refused_is_not_there(cx: &mut TestAppContext) {
    let mut page = Page::new("connector-secret-none", &[], cx);
    click("agents-connectors", page.cx);
    click("agents-connector-new", page.cx);
    let form = page.form();
    let fields = [(NAME, "github"), ("connector-field-Command", "npx")];
    fill(&mut page, &fields);
    click("connector-secret-add", page.cx);
    write("connector-secret-0-name", "TOKEN", page.cx);
    type_in(VALUE, "hush", &mut page);
    page.memory.refuse("/TOKEN", "write password failed: -128");
    click(SAVE, page.cx);
    assert!(wrong(&form, page.cx).starts_with("Not saved: TOKEN was not kept."));
    assert!(page.names().is_empty() && page.memory.entries().is_empty());
    page.memory.refuse("/none", "");
    click(SAVE, page.cx);
    assert_eq!(
        (page.names(), page.memory.entries().len()),
        (vec!["github".to_owned()], 1)
    );
    crate::agents::tests::remove_machine(&page.folder);
}
