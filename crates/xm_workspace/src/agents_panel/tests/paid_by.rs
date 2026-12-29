//! What the agent of a chat is paid by (`agent_chat/paid_by.rs`). The keychain is one in memory, no
//! key is real, and nothing is sent anywhere: the fake agent only keeps what it is told.

use std::sync::mpsc::channel;

use serde_json::{Value, json};
use xm_agents::SignedIn;
use xm_project::{ApiKind, KeptProviders, KeySent, ModelProvider};

use super::connectors::open_with;
use super::*;
use crate::agent_chat::{KEY_SECRET, key_owner};
use crate::secrets::{Secret, Secrets, tests::Memory};
use crate::tests::says_what_it_does;

/// Of the keychain: as in `connectors.rs`.
const MOMENT: Duration = Duration::from_secs(1);
const PATIENCE: Duration = Duration::from_mins(2);
const ADDRESS: &str = "https://a.example/v1";

/// That the fake agent takes a provider for Claude's interface.
const TAKES: &str = r#"--providers=[{"providerId":"main","supported":["anthropic"]}]"#;

fn work() -> ModelProvider {
    ModelProvider {
        name: "Work".into(),
        key: Some(KeySent::XApiKey),
        ways: [(ApiKind::Anthropic, ADDRESS.into())].into(),
    }
}

/// A room whose agent is to be paid by the key `hush` of Work, and the id of that.
pub(super) fn open_paid<'a>(
    name: &str,
    args: &[&str],
    cx: &'a mut TestAppContext,
) -> (Room<'a>, Memory, String) {
    let args = [&[TAKES], args].concat();
    let (mut room, memory) = open_with(&format!("paid-{name}"), &args, cx);
    let id = room.providers().add(&work()).unwrap();
    room.keep_key(&id, "hush");
    room.choose_provider(Some(&id));
    memory.take_asked();
    (room, memory, id)
}

impl Room<'_> {
    fn providers(&self) -> KeptProviders {
        KeptProviders::new(&self.sessions.0)
    }

    pub(super) fn keep_key(&mut self, id: &str, key: &str) {
        let (owner, key) = (key_owner(id), Secret::new(key.into()));
        let kept = self
            .cx
            .update(|_, cx| Secrets::write(&owner, KEY_SECRET, key, cx));
        assert_eq!(self.cx.executor().block_test(kept), Ok(()));
    }

    pub(super) fn choose_provider(&mut self, id: Option<&str>) {
        change_options("fake", self, |it| it.provider = id.map(Into::into));
    }

    pub(super) fn ask_agent(&mut self, method: &'static str) -> Value {
        let (sender, answer) = channel();
        self.chat(|it| {
            let agent = it.sessions().unwrap().agent();
            agent.request(method, Value::Null, move |it| drop(sender.send(it)));
        });
        let answer = answer.recv_timeout(Duration::from_secs(20));
        answer.unwrap().unwrap()
    }

    /// What the agent was asked about its providers, each with how many sessions there were.
    pub(super) fn asked_of_providers(&mut self) -> Value {
        self.ask_agent("_providers")
    }

    pub(super) fn paid_by(&mut self) -> Option<String> {
        self.cx.run_until_parked();
        let said = self.chat(Chat::paid_by).unwrap();
        assert_eq!(said.is_some(), self.is_drawn_now("agent-paid-by"));
        said
    }

    /// There is no session, whatever time goes by, and nothing to sign in to. Gives back why.
    pub(super) fn is_stopped(&mut self) -> String {
        self.until(ChatState::Over);
        self.let_pass(PATIENCE * 2);
        assert_eq!(self.state(), Some(ChatState::Over));
        assert!(self.chat(|it| it.session().is_none_or(|it| !it.was_made())) == Some(true));
        assert_eq!(self.chat(|it| it.ways_in().len()), Some(0));
        self.problem()
    }

    /// The same, when no agent was started at all.
    pub(super) fn is_not_started(&mut self) -> String {
        let why = self.is_stopped();
        assert_eq!(self.chat(|it| it.process_id()).unwrap(), None);
        assert!(!why.contains("hush"), "{why}");
        why
    }
}

/// What the agent is asked when it is given the key of Work, before any session.
pub(super) fn given(key: &str) -> Value {
    let set = json!({"providerId": "main", "apiType": "anthropic", "baseUrl": ADDRESS,
        "headers": {"x-api-key": key}});
    json!([
        ["providers/list", {}, 0],
        ["providers/set", set, 0],
        ["providers/list", {}, 0]
    ])
}

#[gpui::test]
fn the_agent_has_the_key_before_its_session_and_the_chat_says_so(cx: &mut TestAppContext) {
    let quota = json!({"pools": [{"label": "Plan", "meters":
        [{"label": "Limit", "usedPercent": 95.0, "window": "PT1H"}]}]});
    let (mut room, memory, id) = open_paid("given", &[&format!("--quota={quota}")], cx);
    room.click("agent-acme-fake");
    room.until(ChatState::Ready);
    assert_eq!(room.asked_of_providers(), given("hush"));
    assert_eq!(room.paid_by().as_deref(), Some("Key: Work"));
    assert_eq!(memory.take_asked(), [format!("xmide://provider/{id}/key")]);
    // Its own interface is started without the key.
    let terminal = "agent-terminal-acme-fake";
    says_what_it_does(
        terminal,
        "Open in a Terminal, with Its Own Sign-in",
        room.cx,
    );
    // The limits of the subscription do not count, and its account has no part in it.
    room.say(&format!("quota {quota}\nsay One."));
    assert_eq!(room.chat(|it| it.quota().is_none()), Some(true));
    assert!(!room.is_drawn_now("agent-quota-near") && !room.is_drawn_now("agent-account"));
    assert_eq!(room.paid_by().as_deref(), Some("Key: Work"));
    room.say_and_leave("exceed {}");
    room.until_chat("the refusal", |it| it.problem().is_some());
    let used_up = "The fake refused the prompt: the quota of the key Work is used up.";
    assert!(room.problem().starts_with(used_up), "{}", room.problem());
    // What the agent says of its tools is known all the same.
    let key = agent("fake", &[]).key;
    let agents = room.cx.update(|_, cx| Agents::global(cx));
    agents.read_with(room.cx, |it, _| {
        assert_eq!(it.takes_tools(&key), Some(false));
        assert_eq!(it.signed_in(&key), SignedIn::Unknown);
    });

    // Another chat looks at it again.
    room.keep_key(&id, "hush-2");
    room.leave_anyway();
    room.click("agent-acme-fake");
    room.until(ChatState::Ready);
    assert_eq!(room.asked_of_providers(), given("hush-2"));
    // And without a provider it is as if there were none.
    room.choose_provider(None);
    room.leave_anyway();
    memory.take_asked();
    room.click("agent-acme-fake");
    room.until(ChatState::Ready);
    assert_eq!(
        (room.asked_of_providers(), room.paid_by()),
        (json!([]), None)
    );
    assert!(memory.take_asked().is_empty());
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn an_agent_without_a_provider_is_started_at_once_and_as_before(cx: &mut TestAppContext) {
    // Without a keychain: whatever asked for one would panic.
    let mut room = open("paid-none", &[TAKES], cx);
    room.trust();
    room.click("agent-acme-fake");
    assert!(room.chat(|it| it.process_id()).unwrap().is_some());
    room.until(ChatState::Ready);
    assert_eq!(room.asked_of_providers(), json!([]));
    let work = room.work();
    assert_eq!(room.all_told(), json!([{"cwd": work, "mcpServers": []}]));
    assert_eq!(room.paid_by(), None);
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn without_the_key_no_agent_is_started(cx: &mut TestAppContext) {
    let (mut room, memory, _) = open_paid("missing", &[], cx);
    let mut why = |provider: Option<ModelProvider>, key: Option<&str>| {
        let id = match provider {
            Some(provider) => room.providers().add(&provider).unwrap(),
            None => "gone".into(),
        };
        if let Some(key) = key {
            room.keep_key(&id, key);
        }
        room.choose_provider(Some(&id));
        memory.take_asked();
        if room.state().is_some() {
            room.leave_anyway();
        }
        room.click("agent-acme-fake");
        let why = room.is_not_started();
        (why, room.paid_by().unwrap(), memory.take_asked().len())
    };
    let named = |name: &str| ModelProvider {
        name: name.into(),
        ..work()
    };
    let was = "The fake was not started, as it cannot be given its key";

    let (said, key, asked) = why(None, None);
    assert!(
        said.starts_with(was) && said.contains("gone.toml cannot be used"),
        "{said}"
    );
    assert_eq!((&*key, asked), ("Key: not known", 0));

    let (said, key, asked) = why(Some(named("One")), None);
    let expected =
        "The secret is not in the system's keychain, or xmide was not allowed to read it.";
    assert_eq!(said, format!("{was} One. {expected}"));
    assert_eq!((&*key, asked), ("Key: One", 1));

    let (said, ..) = why(Some(named("Two")), Some("hush\nhush"));
    assert!(said.contains("the key has a line break"), "{said}");
    let (said, ..) = why(Some(named("Three")), Some(&"hush".repeat(5000)));
    assert!(said.contains("larger than 16 KB"), "{said}");
    let (said, ..) = why(Some(named("Four")), Some("hu sh"));
    assert!(said.contains("the key has a space"), "{said}");

    // Nothing is asked of the keychain for one that is given to nobody anyway.
    let mut none = named("Five");
    none.key = None;
    let mut chat = named("Six");
    chat.ways = [(ApiKind::OpenaiChat, ADDRESS.into())].into();
    let mut both = named("Seven");
    both.ways.insert(ApiKind::OpenaiResponses, ADDRESS.into());
    for (provider, expected) in [
        (none, "It has no key, and"),
        (chat, "It has no address of a kind"),
        (both, "It has several addresses"),
    ] {
        let (said, _, asked) = why(Some(provider), Some("hush"));
        assert!(said.contains(expected) && asked == 0, "{asked} {said}");
    }

    memory.refuse("/key", "reading password failed: -25308");
    let (said, ..) = why(Some(named("Eight")), None);
    assert!(said.contains("The system's keychain is locked."), "{said}");
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn an_agent_that_does_not_take_the_key_makes_no_session(cx: &mut TestAppContext) {
    let (mut room, _, _) = open_paid("refuses", &["--provider=refuse"], cx);
    let mut said = |args: &[&str]| {
        change_options("fake", &mut room, |it| {
            it.args = Some(args.iter().map(ToString::to_string).collect());
            it.given_to = Some("fake".into());
        });
        if room.state().is_some() {
            room.leave_anyway();
        }
        room.click("agent-acme-fake");
        room.until_chat("why", |it| it.problem().is_some_and(|it| it.said.is_some()));
        let problem = room.is_stopped();
        assert_eq!(
            problem,
            "The fake was not given the key Work, so there is no chat."
        );
        assert_eq!(room.paid_by().as_deref(), Some("Key: Work"));
        let said = room.said();
        assert!(!said.contains("hush"), "{said}");
        said
    };
    let refused = said(&[TAKES, "--provider=refuse"]);
    assert!(
        refused.contains("it refused the provider of models: no [hidden]"),
        "{refused}"
    );
    assert!(said(&[]).contains("it does not take a provider of models from xmide"));
    assert!(said(&[TAKES, "--provider=forget"]).contains("does not say that it uses it"));
    let other = r#"--providers=[{"providerId":"main","supported":["openai"]}]"#;
    assert!(said(&[other]).contains("no provider with the interface of Anthropic"));
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn the_keychain_is_waited_for_and_then_there_is_no_chat(cx: &mut TestAppContext) {
    let (mut room, memory, _) = open_paid("silent", &[], cx);
    let silent = memory.ignore("/key");
    room.click("agent-acme-fake");
    room.until_keychain(&memory, "/key");
    let now = (room.state(), room.problem());
    assert_eq!(now, (Some(ChatState::Starting), String::new()));
    room.let_pass(MOMENT);
    let waits = "Waiting for the system's keychain, which has the key Work. ";
    assert!(room.problem().starts_with(waits), "{}", room.problem());
    assert_eq!(room.chat(|it| it.process_id()).unwrap(), None);
    // Left, and the answer comes too late.
    room.click("agent-leave");
    drop(silent);
    room.let_pass(PATIENCE);
    assert_eq!(room.state(), None);
    assert!(
        room.panel
            .read_with(room.cx, |it, cx| it.chat.read(cx).is_alone())
    );

    let silent = memory.ignore("/key");
    memory.take_asked();
    room.click("agent-acme-fake");
    room.until_keychain(&memory, "/key");
    room.let_pass(PATIENCE);
    let why = room.is_not_started();
    assert!(
        why.ends_with("Work. The system's keychain did not answer."),
        "{why}"
    );
    drop(silent);
    room.let_pass(MOMENT);
    room.is_not_started();
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn what_changes_while_the_keychain_is_asked_starts_nothing(cx: &mut TestAppContext) {
    let (mut room, memory, id) = open_paid("changed", &[], cx);
    let other = ModelProvider {
        ways: [(ApiKind::Anthropic, "https://b.example".into())].into(),
        ..work()
    };
    // What it is, that it was written again with the same, and that another or none is chosen.
    for change in 0..4 {
        let silent = memory.ignore("/key");
        memory.take_asked();
        room.click("agent-acme-fake");
        room.until_keychain(&memory, "/key");
        let kept = room.providers();
        match change {
            0 => kept.write(&id, &work(), &other).unwrap(),
            1 => {
                std::thread::sleep(Duration::from_millis(20));
                kept.write(&id, &other, &other).unwrap();
            }
            2 => room.choose_provider(Some("another")),
            _ => room.choose_provider(None),
        }
        drop(silent);
        let why = room.is_not_started();
        assert!(
            why.ends_with("It was changed or removed meanwhile."),
            "{why}"
        );
        room.choose_provider(Some(&id));
        room.leave_anyway();
    }
    let silent = memory.ignore("/key");
    memory.take_asked();
    room.click("agent-acme-fake");
    room.until_keychain(&memory, "/key");
    let trusted = TrustedFolders::new(Some(&room.sessions.0));
    trusted.forget(&room.work()).unwrap();
    drop(silent);
    room.until(ChatState::Over);
    assert!(room.problem().starts_with("Agents may not work in "));
    assert_eq!(room.chat(|it| it.process_id()).unwrap(), None);
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn the_key_is_not_shown_when_the_agent_says_it(cx: &mut TestAppContext) {
    let (mut room, _, id) = open_paid("said", &["--provider=print"], cx);
    // As what the fake agent prints.
    let key = "x".repeat(30);
    room.keep_key(&id, &key);
    room.click("agent-acme-fake");
    room.until(ChatState::Ready);
    room.until_chat("what it printed", |it| it.printed().contains("[hidden]"));
    assert!(!room.chat(Chat::printed).unwrap().contains(&key));
    let notice = json!({"sessionUpdate": "notice", "severity": "error",
        "title": format!("one: {key}"), "description": key});
    room.say(&format!("update {notice}\nprint 30"));
    let session = |it: &Chat| format!("{:?}", &it.session().unwrap().conversation().entries()[1..]);
    let all = room.chat(session).unwrap();
    assert!(!all.contains(&key) && all.contains("[hidden]"), "{all}");
    // Much more than is kept of it: no part of the key is left at the start.
    room.say(&"print 30\n".repeat(400));
    room.until_chat("the rest", |it| {
        let printed = it.printed();
        printed.len() > 100 && !printed.contains("given")
    });
    let printed = room.chat(Chat::printed).unwrap();
    assert!(!printed.contains('x'), "{printed}");
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn a_key_that_is_refused_later_is_said_as_such(cx: &mut TestAppContext) {
    let account = std::env::temp_dir().join(format!("xm-account-paid-{}", std::process::id()));
    let _ = std::fs::remove_file(&account);
    let its = format!("--account={}", account.display());
    let refused = "The fake did not go on: the key Work may have been refused.";
    // Of the session, and of a prompt.
    let (mut room, ..) = open_paid("refused", &[&its], cx);
    room.click("agent-acme-fake");
    assert_eq!(room.is_stopped(), refused);
    change_options("fake", &mut room, |it| {
        it.args = Some(vec![TAKES.into(), its.clone(), "--late-refusal".into()]);
        it.given_to = Some("fake".into());
    });
    room.leave_anyway();
    room.click("agent-acme-fake");
    room.until(ChatState::Ready);
    room.send("say One.");
    room.until_chat("the no", |it| it.problem().is_some());
    room.cx.run_until_parked();
    assert_eq!(room.problem(), refused);
    // There is nothing to sign in to, and nothing is known of the account of the agent.
    let agents = room.cx.update(|_, cx| Agents::global(cx));
    let said = agents.read_with(room.cx, |it, _| it.signed_in(&agent("fake", &[]).key));
    assert_eq!(said, SignedIn::Unknown);
    assert_eq!(room.chat(|it| it.ways_in().len()), Some(0));
    assert!(!room.is_drawn_now("agent-account-block"));
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn a_past_chat_is_not_sent_to_who_has_the_key(cx: &mut TestAppContext) {
    let folder = format!("xmide-agents-paid-old-{}/work", std::process::id());
    let folder = std::env::temp_dir().canonicalize().unwrap().join(folder);
    let kept = json!([{"sessionId": "a", "title": "One", "cwd": folder, "script": "say Before.",
        "updatedAt": "2020-01-02T03:04:05Z"}]);
    let (mut room, ..) = open_paid("old", &[&format!("--kept={kept}")], cx);
    room.click("agent-past-acme-fake");
    room.until_chat("the list", |it| it.past_rows().len() == 1);
    assert_eq!(room.paid_by().as_deref(), Some("Key: Work"));
    room.click("agent-past-0");
    assert!(
        room.told()
            .starts_with("xmide cannot open a past chat with a key yet")
    );
    assert_eq!(
        room.chat(|it| it.is_listing() && it.session().is_none()),
        Some(true)
    );
    room.choose_provider(None);
    room.leave_anyway();
    room.click("agent-past-acme-fake");
    room.until_chat("the list", |it| it.past_rows().len() == 1);
    room.click("agent-past-0");
    room.until(ChatState::Ready);
    remove_machine(&room.folder.0);
}
