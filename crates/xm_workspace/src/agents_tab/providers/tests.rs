use std::fs;

use gpui::{Entity, TestAppContext};
use xm_project::KeySent;

use super::super::connectors::tests::Page;
use super::super::tests::click;
use super::*;
use crate::AgentKey;
use crate::agent_chat::offered;
use crate::agents::tests::remove_machine;
use crate::kept_secrets::MOMENT;
use crate::secrets::{Secret, Secrets};

const REFUSED: &str = "delete password failed: -128";

pub(crate) fn provider(name: &str) -> ModelProvider {
    ModelProvider {
        name: name.into(),
        key: Some(KeySent::XApiKey),
        half_saved: false,
        key_saved: None,
        model: None,
        ways: [(ApiKind::Anthropic, "https://api.anthropic.com".into())].into(),
    }
}

impl Page<'_> {
    pub(crate) fn providers(&self) -> KeptProviders {
        KeptProviders::new(&self.folder.join("sessions"))
    }

    /// Keeps one with a key, and gives its id.
    pub(crate) fn add(&mut self, provider: &ModelProvider) -> String {
        let id = self.providers().add(provider).unwrap();
        let (owner, key) = (key_owner(&id), Secret::new("hush".into()));
        let its = key_saved_for(provider);
        let written =
            |_: &mut Window, cx: &mut App| Secrets::write(&owner, KEY_SECRET, &its, key, cx);
        let written = self.cx.update(written);
        assert_eq!(self.cx.executor().block_test(written), Ok(()));
        self.memory.take_asked();
        id
    }

    /// Has the agent of this machine use it, as the user says yes to it now.
    pub(crate) fn choose(&mut self, id: Option<&str>) {
        let key = AgentKey {
            owner: "acme".into(),
            id: "one".into(),
        };
        let agents = self.agents();
        let accepted = id.and_then(|id| offered(&self.providers().read(id).ok()?, false).ok());
        agents.update(self.cx, |it, cx| {
            let changed = it.change_options(
                &key,
                |_, it| {
                    (it.provider, it.accepted) = (id.map(Into::into), accepted);
                    Ok(())
                },
                cx,
            );
            changed.unwrap();
        });
        self.cx.run_until_parked();
    }

    fn agents(&mut self) -> Entity<Agents> {
        self.tab.read_with(self.cx, |tab, _| tab.agents.clone())
    }

    pub(crate) fn listed_providers(&self) -> Vec<String> {
        let all = self.providers().all().into_iter();
        all.map(|(id, it)| it.map_or(id, |it| it.name)).collect()
    }

    fn not_removed(&mut self) -> String {
        let problem = |tab: &AgentsTab, _: &_| tab.providers.list.problem.clone();
        self.tab.read_with(self.cx, problem).unwrap_or_default().1
    }

    /// What is asked before the first is removed.
    fn question(&mut self) -> (String, String) {
        self.tab.read_with(self.cx, |tab, cx| {
            let kept = tab.providers.list.kept.as_ref().unwrap();
            KeptProviders::question(tab, &kept[0], cx)
        })
    }

    fn remove_first(&mut self) {
        click("agents-provider-0-remove", self.cx);
        self.cx.simulate_prompt_answer("Remove");
        self.cx.run_until_parked();
    }

    fn says_that_one_is_gone(&mut self) -> bool {
        let gone = |tab: &AgentsTab, cx: &App| tab.render_without_provider(cx).is_some();
        self.tab.read_with(self.cx, gone)
    }
}

#[gpui::test]
fn each_is_told_by_whose_it_is_and_who_uses_it(cx: &mut TestAppContext) {
    let mut page = Page::new("providers-page", &[], cx);
    page.cx.dispatch_action(crate::OpenModelProviders);
    page.cx.run_until_parked();
    assert!(page.is_drawn("agents-providers-page") && page.is_drawn("agents-providers-none"));
    let id = page.add(&provider("Work"));
    let other = page.add(&provider("Home"));
    page.choose(Some(&id));
    click("agents-look-again", page.cx);
    page.cx.run_until_parked();
    assert!(page.is_drawn("agents-provider-0") && page.is_drawn("agents-provider-1"));
    let agents = page.agents();
    let users = |id: &str, page: &mut Page| agents.read_with(page.cx, |it, _| used_by(id, it));
    assert_eq!(users(&id, &mut page), ["one"]);
    assert_eq!(users(&other, &mut page), Vec::<String>::new());
    // Nothing is asked of the keychain to show them.
    assert!(page.memory.asked().is_empty());

    let ways = [
        (ApiKind::Anthropic, "https://api.anthropic.com"),
        (ApiKind::OpenaiResponses, "http://localhost:8080/v1"),
        (ApiKind::OpenaiChat, "https://a.example/v1"),
    ];
    let told = ways.map(|(kind, address)| what_it_is((&kind, &address.to_owned())));
    let expected = [
        "Anthropic, at api.anthropic.com",
        "An address of your own for agents that work with OpenAI, at localhost:8080",
        "An address of your own for agents that work with OpenAI, by its older interface \
         (Chat Completions), at a.example",
    ];
    assert_eq!(told, expected);

    // The page of the connectors takes its place, and an agent that of any.
    let open = |tab: &AgentsTab, _: &App| {
        let (connectors, providers) = (&tab.connectors.list, &tab.providers.list);
        (connectors.is_open, providers.is_open)
    };
    assert_eq!(page.tab.read_with(page.cx, open), (false, true));
    click("agents-connectors", page.cx);
    assert_eq!(page.tab.read_with(page.cx, open), (true, false));
    // Closed from one of its buttons, it leaves the keyboard to the search.
    page.cx.simulate_keystrokes("tab escape");
    let search = page.tab.read_with(page.cx, |tab, _| tab.query.clone());
    let has_keyboard = |window: &mut Window, cx: &mut App| {
        gpui::Focusable::focus_handle(&search, cx).is_focused(window)
    };
    assert!(page.cx.update(has_keyboard));
    click("agents-providers", page.cx);
    click("agents-row-acme-one", page.cx);
    assert_eq!(page.tab.read_with(page.cx, open), (false, false));
    // With the keyboard: Escape closes it, and Backspace asks.
    click("agents-providers", page.cx);
    page.cx.simulate_keystrokes("tab escape");
    assert_eq!(page.tab.read_with(page.cx, open), (false, false));
    click("agents-providers", page.cx);
    page.cx.simulate_keystrokes("down backspace");
    page.cx.simulate_prompt_answer("Remove");
    page.cx.run_until_parked();
    assert_eq!(page.listed_providers(), ["Work"]);
    remove_machine(&page.folder);
}

#[gpui::test]
fn one_is_removed_with_its_key_first_and_its_agents_are_told(cx: &mut TestAppContext) {
    let mut page = Page::new("providers-page-remove", &[], cx);
    let id = page.add(&provider("Work"));
    click("agents-providers", page.cx);
    let (question, detail) = page.question();
    assert_eq!(question, "Remove the provider Work?");
    assert!(detail.starts_with("First its key is taken out of the system's keychain."));
    assert!(
        detail.ends_with("until it ends. No agent uses it."),
        "{detail}"
    );
    page.choose(Some(&id));
    let (_, detail) = page.question();
    let expected = "Used by one. Their new chats do not start then: each says why, and offers the \
                    agent's own sign-in for that chat alone.";
    assert!(detail.ends_with(expected), "{detail}");
    assert!(!page.says_that_one_is_gone());

    page.memory.refuse("/key", REFUSED);
    page.remove_first();
    let why = "Not removed: the key is still in the system's keychain. The system's keychain did \
               not allow it. Remove it again to try once more.";
    assert_eq!(page.not_removed(), why);
    assert!(page.is_drawn("agents-providers-problem"));
    assert_eq!(page.listed_providers(), ["Work"]);

    // The key goes before the file.
    page.memory.refuse("/none", "");
    let silent = page.memory.ignore("/key");
    page.remove_first();
    page.cx.executor().advance_clock(MOMENT);
    page.cx.run_until_parked();
    assert!(page.is_drawn("agents-provider-wait"));
    assert_eq!(page.listed_providers(), ["Work"]);
    assert_eq!(page.memory.entries().len(), 1);
    drop(silent);
    page.cx.run_until_parked();
    assert_eq!(page.listed_providers(), Vec::<String>::new());
    assert_eq!(page.memory.entries(), Vec::<String>::new());
    assert_eq!(page.not_removed(), "");
    // Which one it has stays, for its chats not to go on with another account unasked.
    assert!(page.says_that_one_is_gone() && page.is_drawn("agents-providers-gone"));
    let agents = page.agents();
    assert_eq!(agents.read_with(page.cx, |it, _| used_by(&id, it)), ["one"]);
    page.choose(None);
    assert!(!page.says_that_one_is_gone());
    remove_machine(&page.folder);
}

#[gpui::test]
fn the_key_of_one_whose_file_is_wrong_goes_too(cx: &mut TestAppContext) {
    let mut page = Page::new("providers-page-wrong", &[], cx);
    let id = page.add(&provider("Work"));
    fs::write(page.providers().file(&id), "name = 3").unwrap();
    click("agents-providers", page.cx);
    assert!(page.is_drawn("agents-provider-0-open"));
    let (question, detail) = page.question();
    assert_eq!(question, "Remove the file of this provider?");
    assert!(detail.starts_with("If the system's keychain has a key of it"));
    page.remove_first();
    assert_eq!(page.listed_providers(), Vec::<String>::new());
    assert_eq!(page.memory.entries(), Vec::<String>::new());
    remove_machine(&page.folder);
}

#[gpui::test]
fn one_that_changed_meanwhile_keeps_its_key(cx: &mut TestAppContext) {
    let mut page = Page::new("providers-page-changed", &[], cx);
    let id = page.add(&provider("Work"));
    click("agents-providers", page.cx);
    click("agents-provider-0-remove", page.cx);
    let (was, now) = (provider("Work"), provider("Home"));
    page.providers().write(&id, &was, &now).unwrap();
    page.cx.simulate_prompt_answer("Remove");
    page.cx.run_until_parked();
    assert!(page.not_removed().contains("it was changed meanwhile"));
    assert!(page.memory.asked().is_empty() && page.memory.entries().len() == 1);

    // While the keychain is asked: the key is gone then, and that is said.
    let silent = page.memory.ignore("/key");
    page.remove_first();
    page.providers().write(&id, &now, &was).unwrap();
    drop(silent);
    page.cx.run_until_parked();
    let why = "Not removed: it was changed meanwhile, in another window or by hand. Its key is gone \
               from the system's keychain already.";
    assert_eq!(page.not_removed(), why);
    assert_eq!(page.listed_providers(), ["Work"]);
    remove_machine(&page.folder);
}

#[gpui::test]
fn none_is_said_to_be_gone_when_they_cannot_be_read(cx: &mut TestAppContext) {
    let mut page = Page::new("providers-page-unread", &[], cx);
    let id = page.add(&provider("Work"));
    page.choose(Some(&id));
    let folder = page.folder.join("sessions/providers");
    fs::remove_dir_all(&folder).unwrap();
    fs::write(&folder, "").unwrap();
    click("agents-providers", page.cx);
    assert!(page.is_drawn("agents-provider-0") && !page.says_that_one_is_gone());
    remove_machine(&page.folder);
}

#[gpui::test]
fn the_search_keeps_its_width_beside_the_buttons(cx: &mut TestAppContext) {
    let page = Page::new("providers-page-search", &[], cx);
    for width in [1180.0, 1000.0, 970.0, 900.0, 700.0] {
        page.cx.simulate_resize(gpui::size(px(width), px(900.0)));
        page.cx.run_until_parked();
        let mut bounds = |it| page.cx.debug_bounds(it).unwrap();
        assert!(bounds("agents-search").size.width >= px(125.0), "{width}");
        for button in ["agents-providers", "agents-look-again"] {
            assert!(bounds(button).right() <= px(width), "{button} at {width}");
        }
    }
    remove_machine(&page.folder);
}
