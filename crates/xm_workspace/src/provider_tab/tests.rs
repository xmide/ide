use gpui::{TestAppContext, VisualTestContext};

use super::*;
use crate::agent_chat::key_owner;
use crate::agents::tests::remove_machine;
use crate::agents_tab::connectors::tests::Page;
use crate::agents_tab::providers::tests::provider;
use crate::agents_tab::tests::{click, write};
use crate::secrets::Secrets;

const NAME: &str = "provider-name";
const SAVE: &str = "provider-save";
const KEY: &str = "provider-key";

impl Page<'_> {
    fn new_provider(&mut self) -> Entity<ProviderTab> {
        self.cx.dispatch_action(crate::OpenModelProviders);
        self.cx.run_until_parked();
        click("agents-provider-new", self.cx);
        self.provider_form()
    }

    fn provider_form(&mut self) -> Entity<ProviderTab> {
        self.workspace().read_with(self.cx, |it, _| {
            let last = it.provider_tabs.last().unwrap();
            last.upgrade().unwrap()
        })
    }

    fn type_key(&mut self, key: &str) {
        click(KEY, self.cx);
        self.cx.simulate_input(key);
        self.cx.run_until_parked();
    }

    fn key_of(&mut self, id: &str) -> Option<String> {
        let read = |_: &mut Window, cx: &mut App| Secrets::read(&key_owner(id), KEY_SECRET, cx);
        let read = self.cx.update(read);
        let read = self.cx.executor().block_test(read).ok();
        read.map(|it| it.expose().to_owned())
    }

    fn first_provider(&self) -> (String, ModelProvider) {
        let (id, it) = self.providers().all().remove(0);
        (id, it.unwrap())
    }
}

/// What is said to be wrong, and whether something in it is not saved.
fn state(form: &Entity<ProviderTab>, cx: &mut VisualTestContext) -> (String, bool) {
    form.read_with(cx, |it, cx| {
        let problem = it.sheet.problem.clone().unwrap_or_default();
        assert!(!problem.contains("hush"), "{problem}");
        (problem, it.sheet.data.read(cx).is_modified())
    })
}

#[gpui::test]
fn a_new_one_is_kept_with_its_key_in_the_keychain_alone(cx: &mut TestAppContext) {
    let mut page = Page::new("provider-new", &[], cx);
    let form = page.new_provider();
    let title = |page: &mut Page| form.read_with(page.cx, |it, _| it.title());
    assert_eq!(title(&mut page), "New Provider");
    // Each thing that lacks is said, and nothing is kept until all is there.
    let lacks = |expected: &str, page: &mut Page| {
        click(SAVE, page.cx);
        let expected = format!("Not saved: {expected}.");
        assert_eq!(state(&form, page.cx).0, expected);
        assert!(page.providers().all().is_empty() && page.memory.asked().is_empty());
    };
    lacks("choose whose key it is", &mut page);
    click("provider-service-1", page.cx);
    lacks("it has no name", &mut page);
    write(NAME, "Work ", page.cx);
    lacks("type or paste its key", &mut page);
    page.type_key("hu sh");
    lacks(
        "the key has a space or a letter that none can have",
        &mut page,
    );
    assert!(state(&form, page.cx).1);
    click(KEY, page.cx);
    page.cx.simulate_keystrokes("cmd-backspace");
    page.type_key("hush");
    click(SAVE, page.cx);
    assert_eq!(state(&form, page.cx), (String::new(), false));
    assert_eq!(title(&mut page), "Provider: Work");

    let (id, kept) = page.first_provider();
    let expected = ModelProvider {
        name: "Work".into(),
        key: Some(KeySent::Bearer),
        half_saved: false,
        ways: [(ApiKind::OpenaiResponses, "https://api.openai.com/v1".into())].into(),
    };
    assert_eq!(kept, expected);
    assert_eq!(page.key_of(&id).as_deref(), Some("hush"));
    let text = std::fs::read_to_string(page.providers().file(&id)).unwrap();
    assert!(!text.contains("hush"), "{text}");
    // It stays a key of OpenAI, and there is no field with what was typed.
    form.read_with(page.cx, |it, _| assert!(it.key.is_none() && it.has_key()));

    // One with the same name could be taken for it.
    let other = page.new_provider();
    assert!(other != form);
    click("provider-service-0", page.cx);
    write(NAME, "work", page.cx);
    page.type_key("hush");
    click(SAVE, page.cx);
    assert!(
        state(&other, page.cx)
            .0
            .contains("another one is called Work")
    );
    write(NAME, "Home", page.cx);
    click(SAVE, page.cx);
    assert_eq!(state(&other, page.cx), (String::new(), false));
    let (_, home) = page.providers().all().remove(1);
    assert_eq!(home, Ok(provider("Home")));
    assert_eq!(page.providers().all().len(), 2);
    remove_machine(&page.folder);
}

#[gpui::test]
fn one_is_made_with_the_keyboard_alone(cx: &mut TestAppContext) {
    let mut page = Page::new("provider-keyboard", &[], cx);
    page.cx.dispatch_action(crate::OpenModelProviders);
    page.cx.run_until_parked();
    page.cx.simulate_keystrokes("tab");
    page.press("enter");
    let form = page.provider_form();
    // The name has the keyboard, then each service, the key, and Save at last.
    page.cx.simulate_input("Work");
    page.cx.simulate_keystrokes("tab");
    page.press("enter");
    page.cx.simulate_keystrokes("tab tab");
    page.cx.simulate_input("hush");
    page.cx.simulate_keystrokes("tab");
    page.press("enter");
    assert_eq!(state(&form, page.cx), (String::new(), false));
    let (id, kept) = page.first_provider();
    assert_eq!(kept, provider("Work"));
    assert_eq!(page.key_of(&id).as_deref(), Some("hush"));
    remove_machine(&page.folder);
}
