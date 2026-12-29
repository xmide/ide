use std::fs;

use gpui::TestAppContext;
use xm_project::Server;

use super::*;
use crate::CloseActiveTab;
use crate::agents_tab::connectors::tests::{Page, address, program};
use crate::agents_tab::tests::{click, write};

const NAME: &str = "connector-field-Name";
const SAVE: &str = "connector-save";
const AGENT: &str = "connector-agent-0";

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
fn the_form_is_gone_through_with_the_keyboard(cx: &mut TestAppContext) {
    let mut page = Page::new("connector-form-keys", &[program("github", &[])], cx);
    click("agents-connectors", page.cx);
    page.cx.simulate_keystrokes("enter");
    let form = page.form();
    // The name has the keyboard. Then come the agents, the folders, and the button.
    page.cx.simulate_keystrokes("end");
    page.cx.simulate_input("2");
    let ticked = |page: &mut Page| form.read_with(page.cx, |it, _| it.form.agents.len());
    assert_eq!(ticked(&mut page), 2);
    page.cx.simulate_keystrokes("tab");
    page.press("space");
    assert_eq!(ticked(&mut page), 1);
    page.cx.simulate_keystrokes("shift-tab tab tab tab tab");
    page.press("enter");
    let now = page.first();
    assert_eq!((&*now.name, now.agents.len()), ("github2", 1));
    assert!(matches!(now.server, Server::Program { .. }));
    crate::agents::tests::remove_machine(&page.folder);
}
