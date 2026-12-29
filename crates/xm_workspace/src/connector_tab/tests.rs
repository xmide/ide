use gpui::TestAppContext;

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
