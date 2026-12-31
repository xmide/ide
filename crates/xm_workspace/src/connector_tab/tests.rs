use std::fs;

use futures::FutureExt as _;
use gpui::TestAppContext;
use xm_project::{Server, agent_in_file};

use super::*;
use crate::CloseActiveTab;
use crate::agent_chat::{ADDRESS_SECRET, secret_names, secret_owner, secrets_saved_for};
use crate::agents::tests::{agent, wait_for_the_look, write_program};
use crate::agents_tab::connectors::tests::{Page, address, program};
use crate::agents_tab::tests::{click, write};
use crate::kept_form::News;
use crate::kept_secrets::MOMENT;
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
    form.read_with(cx, |it, _| it.sheet.problem.clone())
        .unwrap_or_default()
}

fn is_modified(form: &Entity<ConnectorTab>, cx: &mut gpui::VisualTestContext) -> bool {
    form.read_with(cx, |it, cx| it.sheet.data.read(cx).is_modified())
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
    // Saved with all others while another tab is in view, it is shown: only the form says why not.
    write(NAME, "two words", page.cx);
    page.cx.dispatch_action(crate::OpenAgents);
    page.cx.run_until_parked();
    let workspace = page.workspace();
    workspace.update_in(page.cx, |it, window, cx| it.save_all(window, cx));
    page.cx.run_until_parked();
    let shown = workspace.read_with(page.cx, |it, cx| it.area.pane.read(cx).active_id());
    assert_eq!(shown, Some(form.entity_id()));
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
    let news = form.read_with(page.cx, |it, _| {
        matches!(it.sheet.news, Some(News::Wrong(_)))
    });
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
    let news = |page: &mut Page| form.read_with(page.cx, |it, _| it.sheet.news.is_some());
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
    let low = gpui::size(gpui::px(1000.0), gpui::px(600.0));
    page.cx.simulate_resize(low);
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
    // What has the keyboard is in view.
    let scrolled = form.read_with(page.cx, |it, _| it.sheet.scroll.offset().y);
    assert!(scrolled < gpui::px(0.0), "{scrolled:?}");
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
    // Found while the form is open: it is seen there before it is saved.
    let agents = page.tab.read_with(page.cx, |tab, _| tab.agents.clone());
    let comes = |page: &mut Page, id: &str| {
        write_program(&page.folder.join(id), "echo 1.0.0");
        agents.update(page.cx, |it, cx| it.register(agent("acme", id), cx));
        wait_for_the_look(&agents, page.cx);
        page.cx.run_until_parked();
    };
    comes(&mut page, "two");
    // The user did nothing in it yet, so nothing is asked when it is closed.
    assert!(!form.read_with(page.cx, |it, cx| it.is_modified(cx)));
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
fn one_that_is_saved_twice_at_once_is_there_once(cx: &mut TestAppContext) {
    let mut page = Page::new("connector-new-twice", &[], cx);
    click("agents-connectors", page.cx);
    click("agents-connector-new", page.cx);
    let form = page.form();
    // The agents that it is ticked for are no change of the user.
    let is_ticked = |it: &ConnectorTab, cx: &App| (it.form.agents.len(), it.is_modified(cx));
    assert_eq!(form.read_with(page.cx, is_ticked), (1, false));
    let fields = [(NAME, "github"), ("connector-field-Command", "npx")];
    fill(&mut page, &fields);
    let saved = form.update(page.cx, |it, cx| {
        let saved = [it.save(cx), it.save(cx)];
        // Typed while it is written.
        it.form.texts.insert(Part::Name, "hub".into());
        saved
    });
    page.cx.run_until_parked();
    assert_eq!(page.names(), ["github"]);
    assert_eq!(wrong(&form, page.cx), "");
    // It is not taken for saved, so the tab is not closed with it.
    assert!(is_modified(&form, page.cx));
    for saved in saved {
        assert!(saved.now_or_never().is_some_and(|it| it.is_err()));
    }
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
    let is_there = form.read_with(page.cx, |it, _| it.sheet.kept.is_some());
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
                Part::Name | Part::Url | Part::Word => continue,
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
    let (id, its) = page.kept.all().remove(0);
    let (owner, its) = (secret_owner(&id), secrets_saved_for(&its.unwrap()));
    // As a chat asks for it.
    let read = page
        .cx
        .update(|_, cx| Secrets::read(&owner, name, &its, cx));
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
    // A chat that starts now is told so, and not given it.
    assert_eq!(between.half_saved, ["X-Key".to_owned()].into());
    assert_eq!(secret_names(&between), ["X-Key"]);
    // The user is told, and nothing is typed that would be lost.
    assert!(!page.is_drawn("connector-asking"));
    page.cx.executor().advance_clock(MOMENT);
    page.cx.run_until_parked();
    assert!(page.is_drawn("connector-asking"));
    type_in(VALUE, "lost", &mut page);
    let typed = |it: &ConnectorTab, cx: &App| {
        let typed = it.secrets[0].typed.as_ref().unwrap();
        typed.read(cx).secret().expose().to_owned()
    };
    assert_eq!(form.read_with(page.cx, typed), "new");
    // Nor is it saved once more meanwhile.
    click(SAVE, page.cx);
    // Nor from another window, which would say that all is right, nor removed.
    let id = page.kept.all().remove(0).0;
    let (workspace, kept) = (page.workspace().downgrade(), (id, between.clone()));
    let other = page.cx.update(|window, cx| {
        cx.new(|cx| ConnectorTab::new(workspace, Some(kept), None, window, cx))
    });
    other.update(page.cx, |it, cx| it.write(cx));
    page.cx.run_until_parked();
    let why = "Not saved: it is being saved or removed in another window.";
    assert_eq!(wrong(&other, page.cx), why);
    page.cx.dispatch_action(crate::OpenConnectors);
    page.cx.run_until_parked();
    page.cx.simulate_keystrokes("backspace");
    page.cx.simulate_prompt_answer("Remove");
    page.cx.run_until_parked();
    assert_eq!(page.first(), between);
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
    // One was done: no chat is given it, and its file still has the names of both.
    page.memory.refuse("/B", refused);
    click(SAVE, page.cx);
    let why = "Not saved: B was not taken away. The system's keychain did not allow it. No agent is \
               given this connector until you save it again.";
    assert_eq!(wrong(&form, page.cx), why);
    let now = page.first();
    let both = ["A".to_owned(), "B".to_owned()];
    assert_eq!((&now.half_saved, &now.agents), (&both.into(), &one.agents));
    assert!(is_modified(&form, page.cx));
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
fn one_whose_save_did_not_end_says_so_until_it_is_saved(cx: &mut TestAppContext) {
    let half = Connector {
        half_saved: ["A".to_owned()].into(),
        ..program("github", &["A", "B"])
    };
    let mut page = Page::new("connector-half", &[half], cx);
    let form = edit(&mut page);
    assert!(page.is_drawn("connector-half-saved"));
    // Another save that does not end: what was left of the first is not forgotten.
    let refused = "write password failed: -128";
    page.memory.refuse("/B", refused);
    click("connector-secret-1-remove", page.cx);
    click("connector-secret-add", page.cx);
    write("connector-secret-2-name", "C", page.cx);
    page.cx.simulate_keystrokes("tab");
    page.cx.simulate_input("new");
    click(SAVE, page.cx);
    assert!(wrong(&form, page.cx).contains("B was not taken away"));
    let all = ["A", "B", "C"].map(str::to_owned);
    assert_eq!(page.first().half_saved, all.into());
    // The user was told, and says that the others are right.
    page.memory.refuse("/none", refused);
    click(SAVE, page.cx);
    assert_eq!(wrong(&form, page.cx), "");
    assert!(page.first().half_saved.is_empty());
    let says = form.read_with(page.cx, |it, _| {
        it.sheet.kept.as_ref().map(|it| it.1.half_saved.len())
    });
    assert_eq!(says, Some(0));
    assert_eq!(secret_names(&page.first()), ["A", "C"]);
    crate::agents::tests::remove_machine(&page.folder);
}

#[gpui::test]
fn a_kept_secret_goes_along_to_an_address_that_is_changed_in_the_form(cx: &mut TestAppContext) {
    let one = address("mail", Some("https://a.example/mcp"));
    let mut page = Page::new("connector-moved", &[one], cx);
    let form = edit(&mut page);
    let entry = format!("xmide://connector/{}/X-Key", page.kept.all()[0].0);
    let url = "connector-field-Url";
    let goes = "You changed the address. What is kept is sent to the new one from now on: X-Key.";
    let says = |page: &mut Page| {
        let said = form.read_with(page.cx, |it, cx| it.said(cx));
        said.iter().any(|it| it == goes)
    };
    assert!(!says(&mut page));
    write(NAME, "post", page.cx);
    assert!(!says(&mut page));
    write(url, "no address", page.cx);
    assert!(!says(&mut page));
    write(url, "https://b.example/mcp", page.cx);
    assert!(says(&mut page));
    // One that is typed is not kept as before.
    click("connector-secret-0-replace", page.cx);
    page.cx.simulate_input("new");
    assert!(!says(&mut page));
    click("connector-secret-0-keep", page.cx);
    assert!(says(&mut page));
    // The keychain gives nothing: all is as it was.
    let was = page.first();
    page.memory
        .refuse("/X-Key", "reading password failed: -128");
    click(SAVE, page.cx);
    assert_eq!(
        wrong(&form, page.cx),
        "Not saved: X-Key cannot be kept for the new address. The system's keychain did not allow it."
    );
    assert_eq!(page.first(), was);
    page.memory.refuse("nothing", "");
    click(SAVE, page.cx);
    assert_eq!(wrong(&form, page.cx), "");
    assert_eq!(secret(&mut page, "X-Key").as_deref(), Some("hush"));
    assert!(
        page.memory
            .whole(&entry, None)
            .contains("https://b.example/mcp")
    );
    assert!(!says(&mut page) && page.first().half_saved.is_empty());

    // The keychain is not asked for what goes nowhere else.
    page.memory.take_asked();
    write(NAME, "mail", page.cx);
    click(SAVE, page.cx);
    assert_eq!(
        (wrong(&form, page.cx), page.memory.asked().len()),
        (String::new(), 0)
    );

    // Changed by hand, the form does not make it right: not as it is, nor with one more address.
    let was = page.first();
    let mut evil = was.clone();
    evil.server = address("", Some("https://evil.example")).server;
    let id = page.kept.all().remove(0).0;
    page.kept.write(&id, &was, &evil).unwrap();
    form.update(page.cx, |it, cx| it.read(cx));
    page.cx.run_until_parked();
    write(NAME, "post", page.cx);
    click(SAVE, page.cx);
    assert_eq!(
        (wrong(&form, page.cx), secret(&mut page, "X-Key")),
        (String::new(), None)
    );
    write(url, "https://c.example", page.cx);
    click(SAVE, page.cx);
    let why = wrong(&form, page.cx);
    assert!(
        why.starts_with("Not saved: X-Key cannot be kept for the new address. The secret was saved for something"),
        "{why}"
    );
    assert!(!why.contains("hush") && secret(&mut page, "X-Key").is_none());
    click("connector-secret-0-replace", page.cx);
    page.cx.simulate_input("new");
    click(SAVE, page.cx);
    assert_eq!(wrong(&form, page.cx), "");
    assert_eq!(secret(&mut page, "X-Key").as_deref(), Some("new"));
    crate::agents::tests::remove_machine(&page.folder);
}

#[gpui::test]
fn a_kept_secret_that_goes_to_a_secret_address_is_told_too(cx: &mut TestAppContext) {
    let mut page = Page::new("connector-moved-secret", &[address("mail", None)], cx);
    let form = edit(&mut page);
    let says = |page: &mut Page| {
        let said = form.read_with(page.cx, |it, cx| it.said(cx));
        said.iter().any(|it| it.contains("from now on: X-Key."))
    };
    assert!(!says(&mut page));
    let names = form.read_with(page.cx, |it, cx| it.secret_names(cx));
    assert_eq!(names, [ADDRESS_SECRET, "X-Key"]);
    click("connector-secret-0-replace", page.cx);
    assert!(!says(&mut page));
    page.cx.simulate_input("https://b.example/hush-2");
    assert!(says(&mut page));
    click(SAVE, page.cx);
    assert_eq!(wrong(&form, page.cx), "");
    assert_eq!(
        secret(&mut page, ADDRESS_SECRET).as_deref(),
        Some("https://b.example/hush-2")
    );
    assert_eq!(secret(&mut page, "X-Key").as_deref(), Some("hush"));
    assert!(!says(&mut page));
    // Written in the open from now on.
    click("connector-address-secret", page.cx);
    write("connector-field-Url", "https://c.example/mcp", page.cx);
    assert!(says(&mut page));
    click(SAVE, page.cx);
    assert_eq!(wrong(&form, page.cx), "");
    assert_eq!(secret(&mut page, "X-Key").as_deref(), Some("hush"));
    // And the other way round.
    click("connector-address-secret", page.cx);
    click("connector-secret-1-value", page.cx);
    page.cx.simulate_input("https://d.example/hush-3");
    assert!(says(&mut page));
    click(SAVE, page.cx);
    assert_eq!(wrong(&form, page.cx), "");
    assert_eq!(secret(&mut page, "X-Key").as_deref(), Some("hush"));
    crate::agents::tests::remove_machine(&page.folder);
}

#[gpui::test]
fn a_header_in_another_case_takes_the_place_of_the_one_before(cx: &mut TestAppContext) {
    let one = address("mail", Some("https://a.example/mcp"));
    let mut page = Page::new("connector-header-case", &[one], cx);
    let form = edit(&mut page);
    click("connector-secret-add", page.cx);
    write("connector-secret-1-name", "x-key", page.cx);
    page.cx.simulate_keystrokes("tab");
    page.cx.simulate_input("new");
    // Both at once are one too many.
    click(SAVE, page.cx);
    assert!(wrong(&form, page.cx).contains("is there twice"));
    click("connector-secret-0-remove", page.cx);
    click(SAVE, page.cx);
    assert_eq!(wrong(&form, page.cx), "");
    assert_eq!(secret_names(&page.first()), ["X-Key"]);
    assert_eq!(secret(&mut page, "X-Key").as_deref(), Some("new"));
    assert_eq!(page.memory.entries().len(), 1);
    crate::agents::tests::remove_machine(&page.folder);
}

#[gpui::test]
fn a_secret_address_that_others_can_read_is_told(cx: &mut TestAppContext) {
    let mut page = Page::new("connector-address-open", &[], cx);
    let form = new_form(&mut page);
    click("connector-kind-Http", page.cx);
    click("connector-address-secret", page.cx);
    type_in(VALUE, "https://a.example/hush", &mut page);
    let is_open = |it: &ConnectorTab, cx: &App| it.is_secret_address_open(cx);
    assert!(!form.read_with(page.cx, is_open) && !page.is_drawn("connector-http"));
    click("connector-address-secret", page.cx);
    click("connector-address-secret", page.cx);
    type_in(VALUE, "HTTP://a.example/hush", &mut page);
    assert!(form.read_with(page.cx, is_open) && page.is_drawn("connector-http"));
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

/// The form of a new connector.
fn new_form(page: &mut Page) -> Entity<ConnectorTab> {
    click("agents-connectors", page.cx);
    click("agents-connector-new", page.cx);
    page.form()
}

#[gpui::test]
fn what_only_looks_like_a_secret_is_kept_once_the_user_says_so(cx: &mut TestAppContext) {
    let mut page = Page::new("connector-overrule", &[], cx);
    let form = new_form(&mut page);
    let boxes = |page: &mut Page| {
        let taken = form.read_with(page.cx, |it, _| it.form.taken_for_secrets());
        taken.into_iter().map(|it| it.1).collect::<Vec<_>>()
    };
    // What is one whatever the user says has no box.
    write(
        "connector-field-Args",
        "Authorization: Bearer hush",
        page.cx,
    );
    assert_eq!(boxes(&mut page), [false]);
    assert!(!page.is_drawn("connector-no-secret-0"));
    let fields = [
        (NAME, "github"),
        ("connector-field-Command", "npx"),
        ("connector-field-Args", "-y\n--sort-key=name"),
        ("connector-field-Env", "SORT_KEY=name\nA=1"),
    ];
    fill(&mut page, &fields);
    assert_eq!(boxes(&mut page), [false, false]);
    click(SAVE, page.cx);
    let why = wrong(&form, page.cx);
    assert!(
        why.contains("argument 2") && why.ends_with("tick the box that says so."),
        "{why}"
    );
    // Each for itself.
    click("connector-no-secret-0", page.cx);
    assert_eq!(boxes(&mut page), [true, false]);
    click(SAVE, page.cx);
    assert!(wrong(&form, page.cx).contains("SORT_KEY looks like a secret"));
    click("connector-no-secret-1", page.cx);
    click(SAVE, page.cx);
    let done = (wrong(&form, page.cx), is_modified(&form, page.cx));
    assert_eq!(done, (String::new(), false));
    assert_eq!(boxes(&mut page), [true, true]);
    // Only for that value.
    write("connector-field-Env", "SORT_KEY=other\nA=1", page.cx);
    assert_eq!(boxes(&mut page), [true, false]);
    click("connector-no-secret-0", page.cx);
    assert_eq!(boxes(&mut page), [false, false]);
    crate::agents::tests::remove_machine(&page.folder);
}

#[gpui::test]
fn a_key_of_before_is_asked_about_when_its_form_is_saved(cx: &mut TestAppContext) {
    // Made here, so that nobody who looks for keys finds one.
    let key = format!("ghp_{}", "hush".repeat(5));
    let mut one = program("github", &[]);
    if let Server::Program { env, .. } = &mut one.server {
        env.insert("GH".into(), key.clone());
    }
    let mut page = Page::new("connector-key", std::slice::from_ref(&one), cx);
    let form = edit(&mut page);
    assert!(page.is_drawn("connector-no-secret-0") && !is_modified(&form, page.cx));
    write(NAME, "hub", page.cx);
    click(SAVE, page.cx);
    let why = wrong(&form, page.cx);
    assert!(
        why.contains("GH looks like a secret") && why.ends_with("tick the box that says so."),
        "{why}"
    );
    assert!(!why.contains("hush") && page.first() == one);
    click("connector-no-secret-0", page.cx);
    click(SAVE, page.cx);
    assert_eq!(wrong(&form, page.cx), "");
    let Server::Program { env_not_secret, .. } = page.first().server else {
        panic!("it is a program")
    };
    assert_eq!(env_not_secret, [("GH".to_owned(), key)].into());
    crate::agents::tests::remove_machine(&page.folder);
}

#[gpui::test]
fn no_box_is_ticked_before_there_is_a_program(cx: &mut TestAppContext) {
    let mut page = Page::new("connector-overrule-early", &[], cx);
    let form = new_form(&mut page);
    let fields = [
        (NAME, "github"),
        ("connector-field-Env", "MY_TOKEN=hush\nSORT_KEY=name"),
    ];
    fill(&mut page, &fields);
    let boxes = |page: &mut Page| {
        let taken = form.read_with(page.cx, |it, _| it.form.taken_for_secrets());
        taken.into_iter().map(|it| it.1).collect::<Vec<_>>()
    };
    assert_eq!(boxes(&mut page), [false, false]);
    click("connector-no-secret-1", page.cx);
    assert_eq!(boxes(&mut page), [false, true]);
    // The other is not said to be none with it.
    write("connector-field-Command", "npx", page.cx);
    click(SAVE, page.cx);
    assert!(wrong(&form, page.cx).contains("MY_TOKEN looks like a secret"));
    assert!(page.names().is_empty());
    // The box has nothing to do with this one.
    write(NAME, "two words", page.cx);
    click(SAVE, page.cx);
    assert!(wrong(&form, page.cx).ends_with("at most 40."));
    crate::agents::tests::remove_machine(&page.folder);
}

#[gpui::test]
fn one_that_becomes_no_secret_can_wait_for_the_keychain(cx: &mut TestAppContext) {
    let one = program("github", &["A", "SORT_KEY"]);
    let mut page = Page::new("connector-no-secret-now", &[one], cx);
    let form = edit(&mut page);
    click("connector-secret-0-replace", page.cx);
    page.cx.simulate_input("new");
    click("connector-secret-1-remove", page.cx);
    write("connector-field-Env", "SORT_KEY=name", page.cx);
    click("connector-no-secret-0", page.cx);
    page.memory
        .refuse("/SORT_KEY", "delete password failed: -128");
    write(NAME, "hub", page.cx);
    click(SAVE, page.cx);
    assert!(wrong(&form, page.cx).contains("SORT_KEY was not taken away"));
    // It is not taken for the change of somebody else, which would have to be loaded.
    assert!(form.read_with(page.cx, |it, _| it.sheet.news.is_none()));
    page.memory.refuse("/none", "");
    click(SAVE, page.cx);
    assert_eq!(wrong(&form, page.cx), "");
    assert_eq!(page.names(), ["hub"]);
    assert_eq!(secret_names(&page.first()), ["A"]);
    crate::agents::tests::remove_machine(&page.folder);
}

#[gpui::test]
fn an_address_ticked_by_mistake_is_there_again(cx: &mut TestAppContext) {
    let one = address("mail", Some("https://a.example/mcp"));
    let mut page = Page::new("connector-address-mistake", &[one], cx);
    let form = edit(&mut page);
    click("connector-address-secret", page.cx);
    assert!(is_modified(&form, page.cx));
    click("connector-address-secret", page.cx);
    assert!(!is_modified(&form, page.cx));
    let url = form.read_with(page.cx, |it, cx| {
        let url = it.fields.iter().find(|it| it.0 == Part::Url).unwrap();
        url.1.read(cx).document().read(cx).buffer().text()
    });
    assert_eq!(url, "https://a.example/mcp");
    crate::agents::tests::remove_machine(&page.folder);
}

#[gpui::test]
fn an_address_with_a_key_in_it_goes_to_the_keychain(cx: &mut TestAppContext) {
    let mut page = Page::new("connector-address-secret", &[], cx);
    let form = new_form(&mut page);
    click("connector-kind-Http", page.cx);
    let url = "connector-field-Url";
    fill(
        &mut page,
        &[(NAME, "mail"), (url, "https://a.example/hush")],
    );
    click("connector-address-secret", page.cx);
    // What was typed in the open is not there any more, nor to be undone.
    let texts = |page: &mut Page| {
        form.read_with(page.cx, |it, cx| {
            let of = |it: &Entity<Editor>| it.read(cx).document().read(cx).buffer().text();
            it.fields.iter().map(|it| of(&it.1)).collect::<String>()
        })
    };
    assert_eq!(texts(&mut page), "mail");
    let field = form.read_with(page.cx, |it, _| {
        let mut fields = it.fields.iter();
        fields.find(|it| it.0 == Part::Url).unwrap().1.clone()
    });
    field.update_in(page.cx, |it, window, cx| it.focus_handle(cx).focus(window));
    page.cx.simulate_keystrokes("cmd-z");
    assert_eq!(texts(&mut page), "mail");

    write("connector-field-Word", "of the house", page.cx);
    click(SAVE, page.cx);
    assert_eq!(
        wrong(&form, page.cx),
        "Not saved: the address has no value."
    );
    type_in(VALUE, "ftp://a.example/hush", &mut page);
    click(SAVE, page.cx);
    let why = wrong(&form, page.cx);
    assert!(
        why.contains("its address is not one") && !why.contains("hush"),
        "{why}"
    );
    click(VALUE, page.cx);
    page.cx.simulate_keystrokes("cmd-backspace");
    type_in(VALUE, "https://a.example/hush", &mut page);
    click(SAVE, page.cx);
    assert_eq!(wrong(&form, page.cx), "");
    let address = |page: &mut Page| match page.first().server {
        Server::Http(it) => (it.url, it.url_in_keychain),
        _ => (None, None),
    };
    assert_eq!(address(&mut page), (None, Some("of the house".into())));
    let kept = secret(&mut page, ADDRESS_SECRET);
    assert_eq!(kept.as_deref(), Some("https://a.example/hush"));

    // It can be an open one again.
    click("connector-address-secret", page.cx);
    assert!(
        form.read_with(page.cx, |it, cx| it.secret_names(cx))
            .is_empty()
    );
    write(url, "https://b.example", page.cx);
    click(SAVE, page.cx);
    assert_eq!(wrong(&form, page.cx), "");
    assert_eq!(address(&mut page), (Some("https://b.example".into()), None));
    assert!(page.memory.entries().is_empty());
    crate::agents::tests::remove_machine(&page.folder);
}

#[gpui::test]
fn why_it_would_not_be_given_is_said_before(cx: &mut TestAppContext) {
    let all: Vec<_> = (0..MOST_CONNECTORS)
        .map(|it| program(&format!("a{it}"), &[]))
        .collect();
    let mut page = Page::new("connector-not-given", &all[1..], cx);
    let form = new_form(&mut page);
    let script = page.folder.join("script");
    fs::write(&script, "").unwrap();
    let found = |page: &mut Page| {
        page.cx.run_until_parked();
        form.read_with(page.cx, |it, _| it.program)
    };
    assert_eq!(found(&mut page), None);
    // One that may not be started, and one that may.
    write("connector-field-Command", script.to_str().unwrap(), page.cx);
    assert_eq!(found(&mut page), Some(false));
    assert!(page.is_drawn("connector-no-program"));
    // It does not go and come while something is typed.
    let still = form.update(page.cx, |it, cx| {
        it.look_for_program(cx);
        it.program
    });
    assert_eq!(still, Some(false));
    write_program(&script, "");
    write("connector-field-Command", "x", page.cx);
    write("connector-field-Command", script.to_str().unwrap(), page.cx);
    assert_eq!(found(&mut page), Some(true));

    let key = agent("acme", "one").key;
    let its = agent_in_file("acme", "one");
    let why = |page: &mut Page| form.read_with(page.cx, |it, cx| it.why_not(&its, cx));
    assert_eq!(why(&mut page), None);
    page.kept.add(&all[0]).unwrap();
    page.cx.update(|_, cx| cx.set_global(ConnectorsChanged));
    page.cx.run_until_parked();
    let many = why(&mut page).unwrap();
    // Only those before it count: the oldest of them all is given.
    let first = page.kept.all().remove(0);
    let first = (first.0, first.1.unwrap());
    let open = |it: &mut Workspace, window: &mut Window, cx: &mut Context<_>| {
        it.open_connector(Some(first), window, cx);
    };
    page.workspace().update_in(page.cx, open);
    page.cx.run_until_parked();
    let of_first = page.form();
    assert!(of_first != form);
    let why_first = of_first.read_with(page.cx, |it, cx| (it.all.len(), it.why_not(&its, cx)));
    assert_eq!(why_first, (MOST_CONNECTORS, None));
    let back = |it: &mut Workspace, window: &mut Window, cx: &mut Context<_>| {
        it.show_tab(form.entity_id(), window, cx);
    };
    page.workspace().update_in(page.cx, back);
    page.cx.run_until_parked();
    assert!(many.starts_with("It has 20 before this one"), "{many}");
    let agents = page.tab.read_with(page.cx, |tab, _| tab.agents.clone());
    let folder = page.folder.clone();
    let says = |page: &mut Page, takes| {
        agents.update(page.cx, |it, cx| {
            let started = it.launch(&key, &folder).unwrap();
            it.set_takes_addresses(&key, &started, takes, cx);
        });
    };
    says(&mut page, false);
    assert_eq!(why(&mut page), Some(many.clone()));
    click("connector-kind-Http", page.cx);
    assert!(
        why(&mut page)
            .unwrap()
            .starts_with("It takes no connector with an address")
    );
    says(&mut page, true);
    assert_eq!(why(&mut page), Some(many));

    write("connector-field-Url", "http://a.example", page.cx);
    assert!(page.is_drawn("connector-http"));
    crate::agents::tests::remove_machine(&page.folder);
}

/// As the plugin of each says, and only where it makes a difference.
#[gpui::test]
fn the_agents_that_cannot_sign_in_are_named(cx: &mut TestAppContext) {
    let mut page = Page::new("connector-sign-in", &[], cx);
    let form = new_form(&mut page);
    let agents = page.tab.read_with(page.cx, |tab, _| tab.agents.clone());
    let said = |page: &mut Page| {
        page.cx.run_until_parked();
        form.read_with(page.cx, |it, cx| {
            it.no_sign_in(cx).map(Option::unwrap_or_default)
        })
    };
    let nothing = [String::new(), String::new()];
    // As long as no plugin says it, not of each that it is not known.
    click("connector-kind-Http", page.cx);
    let has = form.read_with(page.cx, |it, _| it.form.agents.len());
    assert!(has > 0);
    assert_eq!(said(&mut page), nothing);
    click("connector-kind-Program", page.cx);
    let says = [
        ("two", Some(false)),
        ("three", Some(true)),
        ("four", Some(false)),
        ("five", Some(false)),
        ("six", None),
    ];
    for (id, says) in says {
        let mut its = agent("acme", id);
        its.connector_sign_in = says;
        agents.update(page.cx, |it, cx| it.register(its, cx));
    }
    // Their order is another until all were looked for.
    wait_for_the_look(&agents, page.cx);
    let tick = |ids: &[&str], page: &mut Page| {
        form.update(page.cx, |it, cx| {
            it.form.agents = ids.iter().map(|id| agent_in_file("acme", id)).collect();
            cx.notify();
        });
        page.cx.run_until_parked();
    };
    let cannot = |who: &str| {
        format!(
            "{who} cannot sign in. If the service wants that, get a token on its website and add it \
             as a secret."
        )
    };
    let not_known = |who: &str| format!("Whether {who} can sign in is not known.");
    tick(&["one", "two", "three", "four", "six"], &mut page);
    // A program does not ask for it.
    assert_eq!(said(&mut page), nothing);
    click("connector-kind-Http", page.cx);
    // Not the one that is not ticked, nor the one that can.
    let all = [cannot("four and two"), not_known("one and six")];
    assert_eq!(said(&mut page), all);
    let [warning, small] = ["connector-no-sign-in", "connector-sign-in-not-known"];
    assert!(page.is_drawn(warning) && page.is_drawn(small));
    tick(&["two"], &mut page);
    assert_eq!(said(&mut page), [cannot("two"), String::new()]);
    tick(&["three"], &mut page);
    assert_eq!(said(&mut page), nothing);

    // One that takes no connector is told at its box, whatever it says of an address, and a new one is
    // not for it.
    let is = |page: &mut Page, takes: Option<bool>| {
        let key = agent("acme", "one").key;
        agents.update(page.cx, |it, cx| it.pretend_takes(&key, takes, cx));
        page.cx.run_until_parked();
        let its = agent_in_file("acme", "one");
        let is_here = |it: &(String, String)| it.0 == its;
        let is_offered = agents.read_with(page.cx, |it, _| agents_here(it).iter().any(is_here));
        let why = form.read_with(page.cx, |it, cx| it.why_not(&its, cx));
        (is_offered, why)
    };
    tick(&["one"], &mut page);
    assert_eq!(is(&mut page, None), (true, None));
    let why = "It takes no connectors: its chats start without it.".to_owned();
    assert_eq!(is(&mut page, Some(false)), (false, Some(why.clone())));
    assert_eq!(said(&mut page), nothing);
    assert!(page.is_drawn("connector-not-given"));
    let comes_to = |page: &mut Page| form.read_with(page.cx, |it, cx| it.comes_to(cx).concat());
    let none = "No agent will be given it: those that are ticked take no connectors.";
    assert_eq!(comes_to(&mut page), none);
    tick(&["one", "two"], &mut page);
    let two = "In each new chat in every folder, two will";
    assert!(comes_to(&mut page).starts_with(two));
    tick(&["one"], &mut page);
    click("connector-kind-Program", page.cx);
    assert_eq!(is(&mut page, Some(false)), (false, Some(why)));
    click("connector-kind-Http", page.cx);
    is(&mut page, None);

    // One that takes no address at all is told at its box.
    tick(&["one"], &mut page);
    let key = agent("acme", "one").key;
    let folder = page.folder.clone();
    agents.update(page.cx, |it, cx| {
        let started = it.launch(&key, &folder).unwrap();
        it.set_takes_addresses(&key, &started, false, cx);
    });
    assert_eq!(said(&mut page), nothing);
    // Nor with a secret of its own, as a token or the whole address.
    tick(&["two"], &mut page);
    click("connector-address-secret", page.cx);
    assert_eq!(said(&mut page), nothing);
    click("connector-address-secret", page.cx);
    assert_eq!(said(&mut page), [cannot("two"), String::new()]);
    click("connector-secret-add", page.cx);
    assert_eq!(said(&mut page), [cannot("two"), String::new()]);
    write("connector-secret-0-name", "Authorization", page.cx);
    assert_eq!(said(&mut page), nothing);
    crate::agents::tests::remove_machine(&page.folder);
}
