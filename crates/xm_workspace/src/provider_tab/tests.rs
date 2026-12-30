use futures::FutureExt as _;
use gpui::{TestAppContext, VisualTestContext};

use super::*;
use crate::agent_chat::{key_owner, key_saved_for};
use crate::agents::tests::remove_machine;
use crate::agents_tab::connectors::tests::Page;
use crate::agents_tab::providers::tests::provider;
use crate::agents_tab::tests::{click, write};
use crate::kept_form::News;
use crate::kept_secrets::Store as _;
use crate::secrets::Secrets;

const NAME: &str = "provider-name";
const SAVE: &str = "provider-save";
const KEY: &str = "provider-key";
const ADDRESS: &str = "provider-address-0";
const OTHER: &str = "provider-address-1";
const MODEL: &str = "provider-model";
const OLDER: &str = "provider-address-2";
const STRANGER: &str = "provider-somebody-else";

impl Page<'_> {
    /// Opens the form of the first in the list.
    fn edit_provider(&mut self) -> Entity<ProviderTab> {
        self.cx.dispatch_action(crate::OpenModelProviders);
        self.cx.run_until_parked();
        click("agents-provider-0-edit", self.cx);
        self.provider_form()
    }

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
        // As a chat asks for it.
        let its = key_saved_for(&self.providers().read(id).unwrap());
        let owner = key_owner(id);
        let read = |_: &mut Window, cx: &mut App| Secrets::read(&owner, KEY_SECRET, &its, cx);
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
    assert!(kept.key_saved.is_some());
    let expected = ModelProvider {
        name: "Work".into(),
        key: Some(KeySent::Bearer),
        half_saved: false,
        key_saved: kept.key_saved.clone(),
        model: None,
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
    let home = home.unwrap();
    assert!(home.key_saved.is_some() && home.key_saved != kept.key_saved);
    assert_eq!((&*home.name, home.ways), ("Home", provider("Home").ways));
    assert_eq!(page.providers().all().len(), 2);
    remove_machine(&page.folder);
}

#[gpui::test]
fn the_key_is_replaced_and_the_rest_is_changed_without_it(cx: &mut TestAppContext) {
    let mut page = Page::new("provider-replace", &[], cx);
    let id = page.add(&provider("Work"));
    page.choose(Some(&id));
    let form = page.edit_provider();
    assert_eq!(form, page.edit_provider(), "it is open already");
    let said = form.read_with(page.cx, |it, cx| it.said(cx));
    let expected_said = "New chats of one use this key, and all that is said in them goes to: Anthropic, \
                    at api.anthropic.com. Once it is replaced they do not start until you choose it \
                    again, under Who Pays on the page of the agent.";
    let not_tried = "xmide does not try whether the key works.";
    assert_eq!(said, [expected_said, not_tried]);
    write(NAME, "Firm", page.cx);
    click(SAVE, page.cx);
    assert_eq!(page.first_provider(), (id.clone(), provider("Firm")));
    // Neither to show it nor to call it something else is the keychain asked.
    assert!(page.memory.asked().is_empty());

    // It can be left as it was, or be left empty.
    click("provider-key-replace", page.cx);
    page.cx.simulate_input("other");
    assert!(state(&form, page.cx).1);
    click("provider-key-keep", page.cx);
    assert!(!state(&form, page.cx).1);
    click("provider-key-replace", page.cx);
    click(SAVE, page.cx);
    assert_eq!(state(&form, page.cx), (String::new(), false));
    assert_eq!(page.key_of(&id).as_deref(), Some("hush"));
    click("provider-key-replace", page.cx);
    page.cx.simulate_input("other");
    click(SAVE, page.cx);
    assert_eq!(state(&form, page.cx), (String::new(), false));
    assert_eq!(page.key_of(&id).as_deref(), Some("other"));
    // Who said yes to the key of before is asked about this one, whatever it is called.
    let mark = page.first_provider().1.key_saved;
    assert!(mark.is_some());
    write(NAME, "House", page.cx);
    click(SAVE, page.cx);
    let expected = ModelProvider {
        key_saved: mark,
        ..provider("House")
    };
    assert_eq!(page.first_provider(), (id.clone(), expected));
    let said = form.read_with(page.cx, |it, cx| it.said(cx));
    let again = "New chats of one do not start until you choose this key again, under Who Pays on \
                 the page of the agent.";
    assert_eq!(said, [again, not_tried]);
    page.choose(Some(&id));
    let said = form.read_with(page.cx, |it, cx| it.said(cx));
    assert_eq!(said, [expected_said, not_tried]);
    // One without a key has a form too.
    page.add(&ModelProvider {
        key: None,
        ..provider("Mine")
    });
    page.cx.dispatch_action(crate::OpenModelProviders);
    page.cx.run_until_parked();
    let [one, other] = ["agents-provider-0-edit", "agents-provider-1-edit"];
    assert!(page.is_drawn(one) && page.is_drawn(other));
    click(other, page.cx);
    // There is nothing in it to press for a key.
    let [none, header] = ["provider-sent-No Key", "provider-sent-x-api-key"];
    assert!(page.is_drawn(none) && !page.is_drawn(header));
    remove_machine(&page.folder);
}

/// It goes to the same address, so neither the key nor the yes is asked for again.
#[gpui::test]
fn a_model_is_written_and_taken_away_without_the_key(cx: &mut TestAppContext) {
    let mut page = Page::new("provider-model", &[], cx);
    let form = page.new_provider();
    click("provider-service-1", page.cx);
    write(NAME, "Work", page.cx);
    page.type_key("hush");
    click(SAVE, page.cx);
    let (id, first) = page.first_provider();
    assert_eq!(first.model, None);
    page.memory.take_asked();
    for (typed, model) in [
        ("gpt oss", None),
        ("sk-hidden", None),
        (" gpt-oss:20b ", Some("gpt-oss:20b")),
    ] {
        write(MODEL, typed, page.cx);
        click(SAVE, page.cx);
        let (problem, is_modified) = state(&form, page.cx);
        assert_eq!(
            problem.contains("its model is to be one word"),
            model.is_none(),
            "{problem}"
        );
        assert!(!problem.contains("hidden") && is_modified == model.is_none());
        let expected = ModelProvider {
            model: model.map(Into::into),
            ..first.clone()
        };
        assert_eq!(page.first_provider(), (id.clone(), expected));
    }
    assert!(page.memory.take_asked().is_empty());
    // Another form of it shows it.
    let title = form.read_with(page.cx, |it, cx| it.model.read(cx).buffer().text());
    assert_eq!(title.trim(), "gpt-oss:20b");
    write(MODEL, "", page.cx);
    click(SAVE, page.cx);
    assert_eq!(page.first_provider().1, first);
}

#[gpui::test]
fn no_agent_has_it_while_its_key_is_changed(cx: &mut TestAppContext) {
    let mut page = Page::new("provider-between", &[], cx);
    let id = page.add(&provider("Work"));
    let form = page.edit_provider();
    let silent = page.memory.ignore("/key");
    click("provider-key-replace", page.cx);
    page.cx.simulate_input("other");
    let saved = form.update(page.cx, |it, cx| it.save(cx));
    page.cx.run_until_parked();
    let half = page.first_provider().1;
    // From now on, and not only once the keychain has it.
    assert!(half.half_saved && half.key_saved.is_some());
    let now = ModelProvider {
        half_saved: false,
        ..half.clone()
    };
    // Nothing more is typed, and another window neither saves nor removes it.
    page.type_key("x");
    form.read_with(page.cx, |it, cx| {
        let key = it.key.as_ref().unwrap().read(cx).secret();
        assert_eq!(key.expose(), "other");
    });
    let files = page.providers();
    let again = page.cx.update(|_, cx| {
        let was = (id.clone(), half.clone());
        cx.spawn(async move |cx| {
            crate::kept_secrets::keep(files, Some(was), provider("Mine"), Vec::new(), cx).await
        })
    });
    let again = page.cx.executor().block_test(again);
    assert!(again.unwrap_err().0.contains("in another window"));
    drop(silent);
    page.cx.run_until_parked();
    assert_eq!(saved.now_or_never(), Some(Ok(())));
    assert_eq!(page.first_provider().1, now);
    assert_eq!(page.key_of(&id).as_deref(), Some("other"));

    // The keychain says no: the file is as it was, with the key of before.
    page.memory.refuse("/key", "write password failed: -128");
    click("provider-key-replace", page.cx);
    page.cx.simulate_input("third");
    click(SAVE, page.cx);
    let why = "Not saved: the key was not kept. The system's keychain did not allow it.";
    assert_eq!(state(&form, page.cx), (why.into(), true));
    assert_eq!(page.first_provider().1, now);
    // A new one is not there then.
    let new = page.new_provider();
    click("provider-service-0", page.cx);
    write(NAME, "Home", page.cx);
    page.type_key("hush");
    click(SAVE, page.cx);
    assert_eq!(state(&new, page.cx), (why.into(), true));
    assert_eq!(page.providers().all().len(), 1);
    remove_machine(&page.folder);
}

#[gpui::test]
fn one_whose_save_did_not_end_wants_its_key_again(cx: &mut TestAppContext) {
    let mut page = Page::new("provider-half", &[], cx);
    let half = ModelProvider {
        half_saved: true,
        ..provider("Work")
    };
    let id = page.add(&half);
    page.choose(Some(&id));
    let form = page.edit_provider();
    let says_who_uses_it = |page: &mut Page| {
        form.read_with(page.cx, |it, cx| {
            it.said(cx)[0].contains("New chats of one")
        })
    };
    assert!(!says_who_uses_it(&mut page));
    assert!(page.is_drawn("agents-provider-0-half-saved"));
    assert!(page.is_drawn("provider-half-saved") && page.is_drawn(KEY));
    write(NAME, "Firm", page.cx);
    click(SAVE, page.cx);
    let why = "Not saved: type or paste its key.";
    assert_eq!(state(&form, page.cx).0, why);
    assert_eq!(page.first_provider().1, half);
    page.type_key("other");
    click(SAVE, page.cx);
    assert_eq!(state(&form, page.cx), (String::new(), false));
    let kept = page.first_provider().1;
    assert!(kept.name == "Firm" && !kept.half_saved && kept.key_saved.is_some());
    assert_eq!(page.key_of(&id).as_deref(), Some("other"));
    assert!(says_who_uses_it(&mut page));
    std::fs::remove_file(page.providers().file(&id)).unwrap();
    page.cx.update(|_, cx| KeptProviders::tell_changed(cx));
    page.cx.run_until_parked();
    assert!(page.is_drawn("provider-news") && !says_who_uses_it(&mut page));
    remove_machine(&page.folder);
}

#[gpui::test]
fn a_key_never_goes_with_an_address_that_was_not_seen(cx: &mut TestAppContext) {
    let mut page = Page::new("provider-address", &[], cx);
    let id = page.add(&provider("Work"));
    let form = page.edit_provider();
    assert!(!page.is_drawn(STRANGER) && !page.is_drawn(ADDRESS));
    click("provider-key-replace", page.cx);
    page.cx.simulate_input("other");
    // By hand, while the key is typed: that is told before anything is written.
    let mut moved = provider("Work");
    moved.ways = [(ApiKind::Anthropic, "https://a.example".into())].into();
    page.providers()
        .write(&id, &provider("Work"), &moved)
        .unwrap();
    page.memory.take_asked();
    click(SAVE, page.cx);
    let (why, _) = state(&form, page.cx);
    assert!(why.contains("it was changed meanwhile"), "{why}");
    assert!(page.memory.asked().is_empty());
    page.cx.update(|_, cx| KeptProviders::tell_changed(cx));
    page.cx.run_until_parked();
    form.read_with(page.cx, |it, _| {
        assert!(matches!(it.sheet.news, Some(News::Changed(_))));
    });
    click("provider-load", page.cx);
    // Nobody types a key for it without being told.
    assert!(page.is_drawn(STRANGER) && page.is_drawn(ADDRESS));
    // The address is the one of the file, and the key of before is not for it.
    form.read_with(page.cx, |it, _| assert!(it.key.is_none()));
    assert_eq!(page.key_of(&id), None);

    // While the keychain is asked: what somebody else wrote is not written over.
    let silent = page.memory.ignore("/key");
    click("provider-key-replace", page.cx);
    page.cx.simulate_input("other");
    click(SAVE, page.cx);
    let half = page.first_provider().1;
    assert!(half.half_saved);
    page.providers()
        .write(&id, &half, &provider("Work"))
        .unwrap();
    drop(silent);
    page.cx.run_until_parked();
    let (why, _) = state(&form, page.cx);
    assert!(why.contains("it was changed meanwhile"), "{why}");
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
    // The name has the keyboard, then each service, the model, the key, and Save at last.
    page.cx.simulate_input("Work");
    page.cx.simulate_keystrokes("tab");
    page.press("enter");
    page.cx.simulate_keystrokes("tab tab tab tab");
    page.cx.simulate_input("hush");
    page.cx.simulate_keystrokes("tab");
    page.press("enter");
    assert_eq!(state(&form, page.cx), (String::new(), false));
    let (id, kept) = page.first_provider();
    assert_eq!((&*kept.name, kept.ways), ("Work", provider("Work").ways));
    assert_eq!(page.key_of(&id).as_deref(), Some("hush"));
    remove_machine(&page.folder);
}

/// Has `text` in a field, in place of what it had.
fn put(field: &'static str, text: &str, page: &mut Page) {
    click(field, page.cx);
    page.cx.simulate_keystrokes("cmd-a");
    match text {
        "" => page.cx.simulate_keystrokes("backspace"),
        text => page.cx.simulate_input(text),
    }
    page.cx.run_until_parked();
}

/// What is said of an address that is not of the service.
fn stranger(kind: ApiKind, address: &str) -> Option<String> {
    of_somebody_else((&kind, &address.to_owned()), true)
}

#[gpui::test]
fn one_of_an_address_of_ones_own_says_who_gets_the_key(cx: &mut TestAppContext) {
    let mut page = Page::new("provider-own", &[], cx);
    let form = page.new_provider();
    click("provider-service-0", page.cx);
    assert!(!page.is_drawn(ADDRESS));
    click("provider-service-2", page.cx);
    write(NAME, "Firm", page.cx);
    page.type_key("hush-of-the-firm");
    let refused = |address: &str, why: &str, page: &mut Page| {
        put(ADDRESS, address, page);
        click(SAVE, page.cx);
        let (said, _) = state(&form, page.cx);
        assert!(said.contains(why), "{said}");
        assert!(page.providers().all().is_empty() && page.memory.asked().is_empty());
    };
    refused("", "it has no address", &mut page);
    assert!(!page.is_drawn(STRANGER));
    refused(
        "http://a.example",
        "a key is only sent to https://",
        &mut page,
    );
    refused("https://me:w@a.example", "a user or a password", &mut page);
    refused("https://a.example?key=1", "a ? or a #", &mut page);
    refused("https://\u{430}.example", "taken for others", &mut page);
    refused("https://a.example/sk-1", "a key in it", &mut page);
    refused(
        "https://a.example/hush-of-the-firm",
        "the key is in its address",
        &mut page,
    );
    put(ADDRESS, " http://localhost:4000 ", &mut page);
    assert!(page.is_drawn(STRANGER));
    put(OTHER, "https://a.example/v1", &mut page);
    click("provider-sent-x-api-key", page.cx);
    click(SAVE, page.cx);
    assert_eq!(state(&form, page.cx), (String::new(), false));
    let (id, kept) = page.first_provider();
    let ways = [
        (ApiKind::Anthropic, "http://localhost:4000".to_owned()),
        (ApiKind::OpenaiResponses, "https://a.example/v1".to_owned()),
    ];
    assert_eq!((kept.ways, kept.key), (ways.into(), Some(KeySent::XApiKey)));
    assert_eq!(page.key_of(&id).as_deref(), Some("hush-of-the-firm"));

    let (anthropic, openai) = (ApiKind::Anthropic, ApiKind::OpenaiResponses);
    for (kind, address) in [
        (anthropic, "https://api.anthropic.com/"),
        (openai, "https://api.openai.com/v2"),
        (openai, "not one yet"),
    ] {
        assert_eq!(stranger(kind, address), None);
    }
    assert_eq!(
        stranger(anthropic, "https://gw.example:8443/hush").unwrap(),
        "This is not the address of Anthropic, which is api.anthropic.com. Whoever answers \
         at gw.example:8443 gets your key, and all that you and the agent write. If you do not know who \
         that is, type no key here."
    );
    let here = stranger(anthropic, "http://localhost:4000").unwrap();
    assert!(here.contains("any program that got there first"), "{here}");
    let looks = stranger(openai, "https://xn--pi-7kc.openai.com").unwrap();
    assert!(looks.contains("letters that can be taken for others"));
    assert!(stranger(openai, "https://api.anthropic.com").is_some());
    remove_machine(&page.folder);
}

#[gpui::test]
fn a_key_never_goes_along_to_another_address(cx: &mut TestAppContext) {
    let mut page = Page::new("provider-moved", &[], cx);
    let older = (ApiKind::OpenaiChat, "https://c.example".to_owned());
    let of = |address: &str| {
        let own = (ApiKind::Anthropic, address.to_owned());
        [own, older.clone()].into()
    };
    let firm = ModelProvider {
        key: Some(KeySent::Bearer),
        ways: of("https://a.example"),
        ..provider("Firm")
    };
    let id = page.add(&firm);
    page.choose(Some(&id));
    let form = page.edit_provider();
    let is_asked = |page: &mut Page| form.read_with(page.cx, |it, _| it.key.is_some());
    let counts = |page: &mut Page| form.read_with(page.cx, |it, _| it.has_key());
    assert!(page.is_drawn(STRANGER) && !is_asked(&mut page));
    // How it is sent makes no difference for where it goes.
    click("provider-sent-x-api-key", page.cx);
    click(SAVE, page.cx);
    assert_eq!(state(&form, page.cx), (String::new(), false));
    let sent = ModelProvider {
        key: Some(KeySent::XApiKey),
        ..firm
    };
    assert_eq!(page.first_provider().1, sent);
    assert!(page.memory.asked().is_empty());

    for (field, text) in [
        (ADDRESS, "https://b.example"),
        (ADDRESS, "https://a.example/v1"),
        (ADDRESS, ""),
        (OTHER, "https://a.example"),
    ] {
        put(field, text, &mut page);
        assert!(is_asked(&mut page) && !counts(&mut page));
        click(SAVE, page.cx);
        let why = "Not saved: The key that is kept is for the address of before: type it again for \
                   this one.";
        assert_eq!(state(&form, page.cx), (why.into(), true));
        // Nothing is written, and nobody looks at the key.
        assert_eq!(page.first_provider().1, sent);
        assert!(page.memory.asked().is_empty());
        put(ADDRESS, "https://a.example", &mut page);
        put(OTHER, "", &mut page);
        // As it was: the key that is kept is right again.
        assert!(counts(&mut page) && !state(&form, page.cx).1);
        click("provider-key-keep", page.cx);
        assert!(!is_asked(&mut page));
    }

    put(ADDRESS, "https://b.example", &mut page);
    page.type_key("other");
    click(SAVE, page.cx);
    assert_eq!(state(&form, page.cx), (String::new(), false));
    let now = page.first_provider().1;
    assert_eq!(now.ways, of("https://b.example"));
    assert!(!now.half_saved && now.key_saved.is_some());
    assert_eq!(page.key_of(&id).as_deref(), Some("other"));
    let said = form.read_with(page.cx, |it, cx| it.said(cx).remove(0));
    assert!(said.contains("do not start until you choose this key again"));
    remove_machine(&page.folder);
}

#[gpui::test]
fn a_key_of_before_stays_when_only_the_name_is_changed(cx: &mut TestAppContext) {
    let mut page = Page::new("provider-of-before", &[], cx);
    // Of the service, and at an address that somebody wrote in the file, each with the text of then.
    for (nth, address) in ["https://api.anthropic.com", "https://a.example"]
        .into_iter()
        .enumerate()
    {
        let of = |name: &str| {
            format!(
                "name = \"{name}\"\nkey = \"x-api-key\"\nkey_saved = \"mark\"\n\n[ways]\n\
                 anthropic = \"{address}\"\n"
            )
        };
        let id = page.add(&provider("Work"));
        let file = page.providers().file(&id);
        std::fs::write(&file, of("Work")).unwrap();
        let entry = format!("xmide://provider/{id}/key");
        let whole =
            format!("xmide 1 {{\"mark\":\"mark\",\"ways\":{{\"anthropic\":\"{address}\"}}}}\nhush");
        page.memory.whole(&entry, Some(&whole));
        page.cx.update(|_, cx| KeptProviders::tell_changed(cx));
        let form = page.edit_provider();
        assert_eq!(page.is_drawn(ADDRESS), nth == 1);
        form.read_with(page.cx, |it, _| assert!(it.has_key() && it.key.is_none()));
        write(NAME, "Firm", page.cx);
        click(SAVE, page.cx);
        assert_eq!(state(&form, page.cx), (String::new(), false));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), of("Firm"));
        assert_eq!(page.memory.whole(&entry, None), whole);
        assert!(page.memory.asked().is_empty());
        std::fs::remove_file(file).unwrap();
    }
    remove_machine(&page.folder);
}

#[gpui::test]
fn one_on_this_computer_needs_no_key_and_stays_without(cx: &mut TestAppContext) {
    let mut page = Page::new("provider-local", &[], cx);
    let form = page.new_provider();
    let field = |page: &mut Page| form.read_with(page.cx, |it, _| it.key.is_some());
    click("provider-service-2", page.cx);
    write(NAME, "Mine", page.cx);
    page.type_key("hush");
    click("provider-sent-No Key", page.cx);
    // What was typed is gone, and there is no field for it.
    assert!(!field(&mut page));
    let refused = |address: &str, why: &str, page: &mut Page| {
        put(OLDER, address, page);
        click(SAVE, page.cx);
        let (said, _) = state(&form, page.cx);
        assert!(said.contains(why), "{said}");
        assert!(page.providers().all().is_empty());
    };
    for far in [
        "https://a.example/v1",
        "http://192.168.1.2:11434/v1",
        "https://api.openai.com/v1",
    ] {
        refused(
            far,
            "only an address on this computer can be without",
            &mut page,
        );
    }
    // One with a key is asked for it again.
    click("provider-sent-Authorization: Bearer", page.cx);
    assert!(field(&mut page));
    refused(
        "http://localhost:11434/v1",
        "type or paste its key",
        &mut page,
    );
    click("provider-sent-No Key", page.cx);
    click(SAVE, page.cx);
    assert_eq!(state(&form, page.cx), (String::new(), false));
    let (id, kept) = page.first_provider();
    let ways = [(ApiKind::OpenaiChat, "http://localhost:11434/v1".to_owned())];
    assert_eq!(
        (&kept.ways, kept.key, &kept.key_saved),
        (&ways.into(), None, &None)
    );
    assert!(page.memory.asked().is_empty());
    // It stays without: there is nothing to press for a key. Its address is changed at once.
    assert!(!field(&mut page));
    form.read_with(page.cx, |it, _| assert!(it.is_without()));
    put(OLDER, "http://127.0.0.1:8080/v1", &mut page);
    click(SAVE, page.cx);
    assert_eq!(state(&form, page.cx), (String::new(), false));
    let (its, kept) = page.first_provider();
    assert_eq!(
        (its, &*kept.ways[&ApiKind::OpenaiChat]),
        (id, "http://127.0.0.1:8080/v1")
    );
    // Opened again from the list it is the same form.
    let other = page.edit_provider();
    assert!(other == form);
    remove_machine(&page.folder);
}
