//! An agent whose plugin names variables for a provider (decision-154): it is given the key in them
//! and is asked nothing of it.

use std::sync::mpsc::channel;

use serde_json::{Value, json};
use xm_agents::{KindVariables, ProviderKind, ProviderVariables};
use xm_project::{ApiKind, ModelProvider};

use super::paid_by::{ADDRESS, open_paid, work};
use super::*;

const NAMES: [&str; 6] = [
    "FAKE_URL",
    "FAKE_KEY",
    "FAKE_TOKEN",
    "FAKE_MODEL",
    "FAKE_TYPE",
    "FAKE_HEADERS",
];

fn variables() -> ProviderVariables {
    let of = |kind: &str, model: Option<&str>| KindVariables {
        address: "FAKE_URL".into(),
        key: "FAKE_KEY".into(),
        bearer_key: Some("FAKE_TOKEN".into()),
        model: model.map(Into::into),
        env: [("FAKE_TYPE".into(), kind.into())].into(),
    };
    ProviderVariables {
        kinds: vec![
            (ProviderKind::Anthropic, of("anthropic", None)),
            (ProviderKind::OpenAiChat, of("chat", Some("FAKE_MODEL"))),
        ],
        without: vec!["FAKE_HEADERS".into()],
    }
}

impl Room<'_> {
    /// The plugin of the fake agent names them.
    fn name_variables(&mut self) {
        self.cx.update(|_, cx| {
            let agents = Agents::global(cx);
            let key = agent("fake", &[]).key;
            agents.update(cx, |it, _| it.pretend_variables(&key, variables()));
        });
    }

    /// What a program that the agent starts has of [`NAMES`], or the error with that.
    fn has_variables(&mut self, is_quoted: bool) -> Result<Value, String> {
        let (sender, answer) = channel();
        self.chat(|it| {
            let agent = it.sessions().unwrap().agent();
            let asked = json!({"names": NAMES, "quote": is_quoted});
            agent.request("_variables", asked, move |it| drop(sender.send(it)));
        });
        let answer = answer.recv_timeout(Duration::from_secs(20)).unwrap();
        answer.map_err(|error| format!("{error:?} {error}"))
    }
}

#[gpui::test]
fn the_key_is_in_its_variables_in_a_chat_that_it_pays_and_nowhere_else(cx: &mut TestAppContext) {
    let (mut room, _, id) = open_paid("variables", &[], cx);
    room.name_variables();
    room.choose_provider(Some(&id));
    // The user has some of their own, in the form of the agent.
    change_options("fake", &mut room, |it| {
        let own = NAMES.map(|name| (name.to_owned(), "own".to_owned()));
        it.env = Some(own.into());
        // Without the word that has it know the protocol.
        it.args = Some(Vec::new());
        it.given_to = Some("fake".into());
    });
    room.click("agent-acme-fake");
    room.until(ChatState::Ready);
    assert_eq!(room.paid_by().as_deref(), Some("Given the key Work"));
    let given = json!([ADDRESS, "hush", null, null, "anthropic", null]);
    assert_eq!(room.has_variables(false), Ok(given));
    // It is asked nothing of the protocol, which it does not know.
    assert_eq!(room.ask_agent("_providers"), json!([]));

    // What it prints and answers has no key in it, nor has how it was started.
    let error = room.has_variables(true).unwrap_err();
    assert!(
        error.contains("[hidden]") && !error.contains("hush"),
        "{error}"
    );
    let key = agent("fake", &[]).key;
    let agents = room.cx.update(|_, cx| Agents::global(cx));
    let folder = room.work();
    agents.read_with(room.cx, |it, _| {
        // As a terminal of it, and its sign-in, are started: with what is the user's own.
        let own = it.own_interface(&key).unwrap();
        let launched = it.launch(&key, &folder).unwrap();
        for env in [own.env, launched.env] {
            assert!(env.contains(&("FAKE_KEY".into(), "own".into())), "{env:?}");
            assert!(!format!("{env:?}").contains("hush"));
        }
        assert!(launched.provider.is_none());
        // That it knows no protocol for it does not take its variables away.
        let kinds = vec![ProviderKind::Anthropic, ProviderKind::OpenAiChat];
        assert_eq!(it.takes_providers(&key), Some(kinds));
    });

    // Whose quota it was is not known.
    room.say_and_leave("exceed {}");
    room.until_chat("the refusal", |it| it.problem().is_some());
    let used_up = "The fake refused the prompt: the quota of the key Work or of its own account is";
    assert!(room.problem().starts_with(used_up), "{}", room.problem());

    // With its own account it has what the user gave it, and no key of xmide.
    room.leave_anyway();
    room.choose_provider(None);
    room.click("agent-acme-fake");
    room.until(ChatState::Ready);
    assert_eq!(room.has_variables(false), Ok(json!(vec!["own"; 6])));
    assert_eq!(room.paid_by(), None);

    // Another kind has others, and a key that is sent as Bearer another one.
    let other = ModelProvider {
        key: Some(xm_project::KeySent::Bearer),
        model: Some("small-1".into()),
        ways: [
            (ApiKind::OpenaiResponses, "https://b.example".into()),
            (ApiKind::OpenaiChat, "https://c.example".into()),
        ]
        .into(),
        ..work()
    };
    room.providers().write(&id, &work(), &other).unwrap();
    room.keep_key(&id, "hush-2");
    room.choose_provider(Some(&id));
    room.leave_anyway();
    room.click("agent-acme-fake");
    room.until(ChatState::Ready);
    let given = json!(["https://c.example", null, "hush-2", "small-1", "chat", null]);
    assert_eq!(room.has_variables(false), Ok(given));

    // Without the model that it has to be told it is not started.
    let untold = ModelProvider {
        model: None,
        ..other.clone()
    };
    room.providers().write(&id, &other, &untold).unwrap();
    room.leave_anyway();
    room.click("agent-acme-fake");
    let why = room.is_not_started();
    assert!(
        why.ends_with("told a model, and the provider has none."),
        "{why}"
    );
    remove_machine(&room.folder.0);
}

/// What the user said yes to was less: that the agent says itself whether it takes the key.
#[gpui::test]
fn a_yes_of_before_there_were_variables_gives_no_key_in_them(cx: &mut TestAppContext) {
    let (mut room, memory, id) = open_paid("variables-yes", &[], cx);
    change_options("fake", &mut room, |it| {
        it.args = Some(Vec::new());
        it.given_to = Some("fake".into());
    });
    // The plugin is another while the keychain is asked, and then before.
    let silent = memory.ignore("/key");
    memory.take_asked();
    room.click("agent-acme-fake");
    room.until_keychain(&memory, "/key");
    room.name_variables();
    drop(silent);
    let why = room.is_not_started();
    assert!(why.ends_with("changed or removed meanwhile."), "{why}");
    memory.take_asked();
    room.leave_anyway();
    room.click("agent-acme-fake");
    let why = room.is_not_started();
    assert!(
        why.contains("in a variable by now, and you did not say yes"),
        "{why}"
    );
    assert!(memory.take_asked().is_empty());
    room.choose_provider(Some(&id));
    room.leave_anyway();
    room.click("agent-acme-fake");
    room.until(ChatState::Ready);
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn one_that_knows_the_protocol_by_now_gets_no_variables(cx: &mut TestAppContext) {
    let (mut room, _, id) = open_paid("variables-late", &[], cx);
    room.name_variables();
    room.choose_provider(Some(&id));
    room.click("agent-acme-fake");
    let why = room.is_stopped() + &room.said();
    // It had it, so nothing says that it was not given it.
    assert!(why.contains("did not start with the key Work"), "{why}");
    assert!(why.contains("through the protocol by now"), "{why}");
    // After a chat with its own sign-in that is known.
    room.choose_provider(None);
    room.leave_anyway();
    room.click("agent-acme-fake");
    room.until(ChatState::Ready);
    room.until_it_says_what_it_takes();
    room.leave_anyway();
    room.choose_provider(Some(&id));
    room.click("agent-acme-fake");
    room.until(ChatState::Ready);
    assert_eq!(room.asked_of_providers(), super::paid_by::given("hush"));
    assert_eq!(
        room.has_variables(false),
        Ok(json!([null, null, null, null, null, null]))
    );
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn one_without_a_key_is_given_a_word_and_nothing_says_that_it_is_used(cx: &mut TestAppContext) {
    let (mut room, memory, id) = open_paid("variables-local", &[], cx);
    room.name_variables();
    change_options("fake", &mut room, |it| {
        it.args = Some(Vec::new());
        it.given_to = Some("fake".into());
    });
    let local = ModelProvider {
        name: "Mine".into(),
        key: None,
        ways: [(ApiKind::Anthropic, "http://localhost:11434".into())].into(),
        ..work()
    };
    room.providers().write(&id, &work(), &local).unwrap();
    room.choose_provider(Some(&id));
    memory.take_asked();
    room.click("agent-acme-fake");
    room.until(ChatState::Ready);
    let word = "no-key-is-needed-here";
    let given = json!([
        "http://localhost:11434",
        null,
        word,
        null,
        "anthropic",
        null
    ]);
    assert_eq!(room.has_variables(false), Ok(given));
    assert_eq!(room.paid_by().as_deref(), Some("Given the provider Mine"));
    assert!(memory.take_asked().is_empty());
    remove_machine(&room.folder.0);
}
