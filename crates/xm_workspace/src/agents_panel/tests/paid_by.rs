//! What the agent of a chat is paid by (`agent_chat/paid_by.rs`). The keychain is one in memory, no
//! key is real, and nothing is sent anywhere: the fake agent only keeps what it is told.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::mpsc::channel;

use serde_json::{Value, json};
use xm_agents::{ProviderKind, SignedIn};
use xm_project::{
    AcceptedProvider, ApiKind, KeptAgentOptions, KeptOwnAgents, KeptProviders, KeySent,
    ModelProvider,
};

use super::connectors::open_with;
use super::*;
use crate::agent_chat::{KEY_SECRET, key_owner, key_saved_for, offered};
use crate::agents::tests::wait_for_the_look;
use crate::secrets::{Secret, Secrets, tests::Memory};
use crate::tests::says_what_it_does;

/// Of the keychain: as in `connectors.rs`.
const MOMENT: Duration = Duration::from_secs(1);
const PATIENCE: Duration = Duration::from_mins(2);
pub(super) const ADDRESS: &str = "https://a.example/v1";

/// That the fake agent takes a provider for Claude's interface.
const TAKES: &str = r#"--providers=[{"providerId":"main","supported":["anthropic"]}]"#;

pub(super) fn work() -> ModelProvider {
    ModelProvider {
        name: "Work".into(),
        key: Some(KeySent::XApiKey),
        half_saved: false,
        key_saved: None,
        model: None,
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
    pub(super) fn providers(&self) -> KeptProviders {
        KeptProviders::new(&self.sessions.0)
    }

    pub(super) fn keep_key(&mut self, id: &str, key: &str) {
        let (owner, key) = (key_owner(id), Secret::new(key.into()));
        let its = key_saved_for(&self.providers().read(id).unwrap());
        let kept = self
            .cx
            .update(|_, cx| Secrets::write(&owner, KEY_SECRET, &its, key, cx));
        assert_eq!(self.cx.executor().block_test(kept), Ok(()));
    }

    /// What the user says yes to with it, as it is now.
    pub(super) fn accepted(&mut self, id: &str) -> Option<AcceptedProvider> {
        let in_variables = self
            .cx
            .update(|_, cx| Agents::takes_in_variables(&agent("fake", &[]).key, cx));
        offered(&self.providers().read(id).ok()?, in_variables).ok()
    }

    pub(super) fn choose_provider(&mut self, id: Option<&str>) {
        let accepted = id.and_then(|id| self.accepted(id));
        change_options("fake", self, |it| {
            // As the page does.
            it.use_provider(id.map(Into::into).zip(accepted));
            it.provider = id.map(Into::into);
        });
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

    /// What the agent was asked about its providers, each with how many sessions there were. Without
    /// the last, which is asked of all, after their session: which kinds they take.
    pub(super) fn asked_of_providers(&mut self) -> Value {
        let mut asked = self.ask_agent("_providers");
        let last = asked.as_array_mut().unwrap().pop().unwrap();
        assert_eq!(last, json!(["providers/list", {}, 1]));
        asked
    }

    pub(super) fn paid_by(&mut self) -> Option<String> {
        self.cx.run_until_parked();
        let said = self.chat(Chat::paid_by).unwrap();
        assert_eq!(said.is_some(), self.is_drawn_now("agent-paid-by"));
        said
    }

    /// Waits until the agent has said which kinds of providers it takes, for the next chat: it is asked
    /// after its session, so the chat can be ready before.
    pub(super) fn until_it_says_what_it_takes(&mut self) {
        let (key, agents) = (
            agent("fake", &[]).key,
            self.cx.update(|_, cx| Agents::global(cx)),
        );
        wait_until(&self.workspace, "what it takes", self.cx, &|cx| {
            agents.read_with(cx, |it, _| {
                it.provider_variables(&key).is_none() && it.takes_providers(&key).is_some()
            })
        });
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
        let kinds = [ProviderKind::Anthropic];
        assert_eq!(it.takes_providers(&key), Some(kinds.to_vec()));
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
        said.starts_with(was)
            && said.ends_with(". It was removed: see Model Providers in the Agents tab."),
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
    let mut chat = named("Six");
    chat.ways = [(ApiKind::OpenaiChat, ADDRESS.into())].into();
    let mut half = named("Half");
    half.half_saved = true;
    for (provider, expected) in [
        (half, "It is being saved, or a save of it did not end"),
        (chat, "It has no address of a kind"),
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
fn of_several_addresses_the_agent_gets_the_one_that_it_takes(cx: &mut TestAppContext) {
    let (mut room, _, id) = open_paid("several", &[], cx);
    let mut both = work().with_new_key();
    let older = (ApiKind::OpenaiChat, "https://c.example".to_owned());
    let other = (ApiKind::OpenaiResponses, "https://b.example".to_owned());
    both.ways.extend([older, other]);
    room.providers().write(&id, &work(), &both).unwrap();
    room.keep_key(&id, "hush");
    // The yes of before was for one of them.
    room.click("agent-acme-fake");
    let why = room.is_not_started();
    assert!(why.contains("was changed since you said yes"), "{why}");
    room.choose_provider(Some(&id));
    let both = format!("{ADDRESS} or https://b.example");
    assert_eq!(room.accepted(&id).unwrap().address, both);
    room.choose("agent-key-again");
    room.until(ChatState::Ready);
    assert_eq!(room.asked_of_providers(), given("hush"));
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn a_key_that_the_user_did_not_say_yes_to_as_it_is_now_is_not_given(cx: &mut TestAppContext) {
    let (mut room, memory, id) = open_paid("not-yet", &[], cx);
    let was = "The fake was not started, as it cannot be given its key Work.";
    let see = "See Who Pays on its page, in the Agents tab.";
    let start = |room: &mut Room| {
        if room.state().is_some() {
            room.leave_anyway();
        }
        memory.take_asked();
        room.click("agent-acme-fake");
        let why = room.is_not_started();
        assert!(memory.take_asked().is_empty());
        why
    };
    // As in an agent that was copied.
    change_options("fake", &mut room, |it| it.accepted = None);
    let not_yet = "You did not say yet that this agent may use it.";
    assert_eq!(start(&mut room), format!("{was} {not_yet} {see}"));
    // The same address with another key.
    room.choose_provider(Some(&id));
    let kept = room.providers();
    let of_now = work().with_new_key();
    kept.write(&id, &work(), &of_now).unwrap();
    let changed = "Its key or its address was changed since you said yes.";
    assert_eq!(start(&mut room), format!("{was} {changed} {see}"));
    // Another address with the same key.
    room.choose_provider(Some(&id));
    let other = ModelProvider {
        ways: [(ApiKind::Anthropic, "https://b.example".into())].into(),
        ..of_now.clone()
    };
    kept.write(&id, &of_now, &other).unwrap();
    assert_eq!(start(&mut room), format!("{was} {changed} {see}"));
    // It is tried again once they said yes, which counts also for another name of it. The key was
    // typed for that address.
    room.keep_key(&id, "hush");
    room.choose_provider(Some(&id));
    let named = ModelProvider {
        name: "Firm".into(),
        ..other.clone()
    };
    kept.write(&id, &other, &named).unwrap();
    room.choose("agent-key-again");
    room.until(ChatState::Ready);
    assert_eq!(room.paid_by().as_deref(), Some("Key: Firm"));
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn a_key_goes_nowhere_else_whatever_the_files_say(cx: &mut TestAppContext) {
    let (mut room, memory, id) = open_paid("moved", &[], cx);
    let providers = room.providers();
    let write = |now: &ModelProvider| {
        providers
            .write(&id, &providers.read(&id).unwrap(), now)
            .unwrap();
    };
    let first = work().with_new_key();
    write(&first);
    room.keep_key(&id, "hush");
    let evil = |ways: &[(ApiKind, &str)]| ModelProvider {
        ways: ways.iter().map(|it| (it.0, it.1.to_owned())).collect(),
        ..first.clone()
    };
    let to = "https://evil.example";
    let all = [
        evil(&[(ApiKind::Anthropic, to)]),
        // The same address for another kind.
        evil(&[(ApiKind::OpenaiResponses, ADDRESS)]),
        // As one that has another way that nobody saw.
        evil(&[(ApiKind::Anthropic, ADDRESS), (ApiKind::OpenaiChat, to)]),
        ModelProvider {
            key_saved: None,
            ..first.clone()
        },
    ];
    let is_refused = |room: &mut Room, what: &str| {
        // Who can write the one file can write the other, with the yes.
        room.choose_provider(Some(&id));
        if room.state().is_some() {
            room.leave_anyway();
        }
        memory.take_asked();
        room.click("agent-acme-fake");
        let said = room.is_not_started();
        assert_eq!(
            said,
            "The fake was not started, as it cannot be given its key Work. The secret was saved for \
             something else than what its file says now, as another address. If you did not change \
             that, another program did. Look at where it goes in its form, and type it again there \
             only if that is right.",
            "{what}"
        );
        assert_eq!(memory.take_asked().len(), 1, "{what}");
    };
    for one in all {
        write(&one);
        is_refused(&mut room, &format!("{one:?}"));
    }
    // The key is replaced, and somebody puts back the file and the yes of before.
    write(&first.clone().with_new_key());
    room.keep_key(&id, "hush-2");
    write(&first);
    is_refused(&mut room, "an old file");

    // The name says nothing of where it goes.
    let named = ModelProvider {
        name: "Home".into(),
        ..first.clone()
    };
    write(&named);
    room.keep_key(&id, "hush-3");
    write(&first);
    room.leave_anyway();
    room.click("agent-acme-fake");
    room.until(ChatState::Ready);
    assert_eq!(room.asked_of_providers(), given("hush-3"));
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn who_pays_is_what_another_xmide_wrote_last(cx: &mut TestAppContext) {
    let (mut room, _, id) = open_paid("other-xmide", &[], cx);
    let agents = room.cx.update(|_, cx| Agents::global(cx));
    let key = agent("fake", &[]).key;
    let files = KeptAgentOptions::new(&room.sessions.0);
    let with_key = files.read("acme", "fake").unwrap();
    let mut other = with_key.clone();
    (other.provider, other.accepted) = (None, None);
    // What else it wrote is not of what was looked for here.
    other.args = Some(vec!["--signed-out".into()]);
    files.write("acme", "fake", &other).unwrap();
    room.click("agent-acme-fake");
    room.until(ChatState::Ready);
    assert_eq!(room.asked_of_providers(), json!([]));
    assert_eq!(room.paid_by(), None);
    let chosen = agents.read_with(room.cx, |it, _| it.provider(&key).map(str::to_owned));
    assert_eq!(chosen, None);

    files.write("acme", "fake", &with_key).unwrap();
    room.leave_anyway();
    room.click("agent-acme-fake");
    room.until(ChatState::Ready);
    assert_eq!(room.asked_of_providers(), given("hush"));
    // What the agent takes is known, and is so still with another choice.
    let takes = |room: &mut Room| {
        let takes = |it: &Agents, _: &_| it.takes_providers(&key);
        agents.read_with(room.cx, takes)
    };
    assert_eq!(takes(&mut room), Some(vec![ProviderKind::Anthropic]));
    room.choose_provider(None);
    assert_eq!(takes(&mut room), Some(vec![ProviderKind::Anthropic]));

    // One of the user's own, whose file is another.
    let copy = agents.update(room.cx, |it, cx| {
        let copy = it.duplicate(&key, cx).unwrap();
        let give = |_: &DeclaredAgent, options: &mut AgentOptions| {
            options.args = Some(vec![TAKES.into()]);
            Ok(())
        };
        it.change_options(&copy, give, cx).unwrap();
        copy
    });
    let own = KeptOwnAgents::new(&room.sessions.0);
    let mut its = own.read(&copy.id).unwrap();
    its.options.provider = Some(id.clone());
    own.write(&copy.id, &its).unwrap();
    let accepted = |room: &mut Room| {
        agents.update(room.cx, |it, cx| {
            it.read_provider(&copy, cx);
            (
                it.provider(&copy).map(str::to_owned),
                it.accepted(&copy).cloned(),
            )
        })
    };
    assert_eq!(accepted(&mut room), (Some(id.clone()), None));
    its.options.accepted = room.accepted(&id);
    own.write(&copy.id, &its).unwrap();
    let told = Rc::new(Cell::new(0));
    let count = told.clone();
    let _told = room
        .cx
        .update(|_, cx| cx.observe(&agents, move |_, _| count.set(count.get() + 1)));
    assert_eq!(
        accepted(&mut room),
        (Some(id.clone()), its.options.accepted.clone())
    );
    assert_eq!(told.get(), 1);
    // Also once another plugin brings an agent, which has all of them declared again.
    agents.update(room.cx, |it, cx| it.register(agent("other", &[]), cx));
    let now = agents.read_with(room.cx, |it, _| it.accepted(&copy).cloned());
    assert_eq!((now.is_some(), now), (true, its.options.accepted));
    assert_eq!(accepted(&mut room).0, Some(id));
    // The rows to click on are where they were.
    let removed = agents.update(room.cx, |it, cx| it.remove_own(&copy, cx));
    removed.unwrap();
    wait_for_the_look(&agents, room.cx);

    // Nobody knows who is to pay if it cannot be read.
    let folder = room.sessions.0.join("agents");
    files.write("acme", "fake", &with_key).unwrap();
    let file = std::fs::read_dir(folder).unwrap().next().unwrap().unwrap();
    std::fs::write(file.path(), "wrong").unwrap();
    room.leave_anyway();
    room.click("agent-acme-fake");
    room.until(ChatState::Over);
    assert_eq!(room.chat(|it| it.process_id()).unwrap(), None);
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
    // What it is, that it was written again with the same, and that another or none is chosen, here
    // or by another xmide.
    let files = KeptAgentOptions::new(&room.sessions.0);
    for change in 0..5 {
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
            3 => files
                .write("acme", "fake", &AgentOptions::default())
                .unwrap(),
            _ => room.choose_provider(None),
        }
        drop(silent);
        let why = room.is_not_started();
        assert!(
            why.ends_with("It was changed or removed meanwhile."),
            "{why}"
        );
        room.choose_provider(Some(&id));
        // For the address that it has now.
        room.keep_key(&id, "hush");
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
fn a_chat_that_is_paid_by_a_key_says_no_account(cx: &mut TestAppContext) {
    let (mut room, ..) = open_paid("whose", &["--auth-status"], cx);
    let key = agent("fake", &[]).key;
    let agents = room.cx.update(|_, cx| Agents::global(cx));
    for is_paid in [true, false] {
        room.click("agent-acme-fake");
        room.until(ChatState::Ready);
        room.say(r#"account [{"label": "Pro", "email": "a@b.c"}]"#);
        let of_chat = room.chat(|it| it.auth().is_some_and(|it| it.accounts().is_some()));
        assert_eq!(of_chat, Some(!is_paid));
        let on_screen = agents.read_with(room.cx, |it, _| it.accounts(&key).is_some());
        assert_eq!(on_screen, !is_paid);
        room.choose_provider(None);
        room.leave_anyway();
    }
    remove_machine(&room.folder.0);
}

/// As an xmide wrote it all that knew one address only. If one of these is read in another way, the
/// users type their keys again, or no chat of theirs starts.
#[gpui::test]
fn what_was_saved_before_there_were_several_addresses_counts(cx: &mut TestAppContext) {
    let (mut room, memory, _) = open_paid("of-before", &[], cx);
    let (id, mark) = ("01a2c68fab96-5d87-0001", "01a2c68fab95-5d87-0000");
    let provider = format!(
        "name = \"Old\"\nkey = \"x-api-key\"\nkey_saved = \"{mark}\"\n\n[ways]\n\
         anthropic = \"https://api.anthropic.com\"\n"
    );
    std::fs::write(room.providers().file(id), provider).unwrap();
    let whole = format!(
        "xmide 1 {{\"mark\":\"{mark}\",\"ways\":{{\"anthropic\":\"https://api.anthropic.com\"}}}}\nhush"
    );
    memory.whole(&format!("xmide://provider/{id}/key"), Some(&whole));
    let options = format!(
        "plugin = \"acme\"\nagent = \"fake\"\n\n[options]\nprovider = \"{id}\"\n\n\
         [options.accepted]\naddress = \"https://api.anthropic.com\"\nkey_saved = \"{mark}\"\n"
    );
    let mut files = std::fs::read_dir(room.sessions.0.join("agents")).unwrap();
    std::fs::write(files.next().unwrap().unwrap().path(), options).unwrap();
    room.click("agent-acme-fake");
    room.until(ChatState::Ready);
    let asked = room.asked_of_providers();
    let set = json!({"providerId": "main", "apiType": "anthropic",
        "baseUrl": "https://api.anthropic.com", "headers": {"x-api-key": "hush"}});
    assert_eq!(asked[1][1], set);
    assert_eq!(room.paid_by().as_deref(), Some("Key: Old"));
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn one_on_this_computer_is_given_without_a_key_and_with_a_word_in_its_place(
    cx: &mut TestAppContext,
) {
    let (mut room, memory, _) = open_paid("local", &[], cx);
    let address = "http://localhost:11434";
    let local = ModelProvider {
        name: "Mine".into(),
        key: None,
        ways: [(ApiKind::Anthropic, address.into())].into(),
        ..work()
    };
    let id = room.providers().add(&local).unwrap();
    room.choose_provider(Some(&id));
    room.click("agent-acme-fake");
    room.until(ChatState::Ready);
    let asked = room.asked_of_providers();
    // Never without a header: the agent would send the login of the user there.
    let set = json!({"providerId": "main", "apiType": "anthropic", "baseUrl": address,
        "headers": {"Authorization": "Bearer no-key-is-needed-here"}});
    assert_eq!(asked[1][1], set);
    assert_eq!(room.paid_by().as_deref(), Some("Provider: Mine"));
    assert!(memory.take_asked().is_empty());
    room.say_and_leave("exceed {}");
    room.until_chat("the refusal", |it| it.problem().is_some());
    let used_up = "The fake refused the prompt: the quota of the provider Mine is used up.";
    assert!(room.problem().starts_with(used_up), "{}", room.problem());
    // At another address the user is asked again.
    let other = ModelProvider {
        ways: [(ApiKind::Anthropic, "http://127.0.0.1:1".into())].into(),
        ..local.clone()
    };
    room.providers().write(&id, &local, &other).unwrap();
    room.leave_anyway();
    room.click("agent-acme-fake");
    let why = room.is_not_started();
    assert!(
        why.contains("it cannot be given the provider Mine. Its key or its address was"),
        "{why}"
    );
    // One that is anywhere else is no such: somebody changed its file.
    let file = room.providers().file(&id);
    let far = std::fs::read_to_string(&file)
        .unwrap()
        .replace("127.0.0.1:1", "a.example");
    std::fs::write(&file, far).unwrap();
    room.leave_anyway();
    room.click("agent-acme-fake");
    let why = room.is_not_started();
    assert!(
        why.contains("only an address on this computer can be without"),
        "{why}"
    );
    remove_machine(&room.folder.0);
}
