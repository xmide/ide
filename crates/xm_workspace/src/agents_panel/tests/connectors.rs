//! The connectors that a chat is given (`agent_chat/connectors.rs`). The keychain is one in memory,
//! and no program of a connector is ever started: the fake agent only keeps what it is told.

use std::sync::mpsc::channel;

use serde_json::{Value, json};
use xm_project::{Address, Connector, KeptConnectors, Server, agent_in_file};

use super::*;
use crate::agent_chat::{ADDRESS_SECRET, WhyNotGiven, secret_owner, secrets_saved_for};
use crate::secrets::tests::Memory;
use crate::secrets::{Secret, SecretError, Secrets};

/// After it the chat says that it waits for the keychain, and after the other it does not wait.
const MOMENT: Duration = Duration::from_secs(1);
const PATIENCE: Duration = Duration::from_mins(2);

fn connector(name: &str, server: Server) -> Connector {
    Connector {
        name: name.into(),
        folder: None,
        agents: [agent_in_file("acme", "fake")].into(),
        half_saved: [].into(),
        server,
    }
}

/// A program that is in the `PATH` of every machine, with these secrets.
pub(super) fn program(name: &str, secrets: &[&str]) -> Connector {
    let server = Server::Program {
        command: "cat".into(),
        args: vec!["-u".into()],
        env: [("LOG".into(), "some".into())].into(),
        env_in_keychain: secrets.iter().map(ToString::to_string).collect(),
        args_not_secret: [].into(),
        env_not_secret: [].into(),
    };
    connector(name, server)
}

fn address(name: &str, url: Option<&str>, headers: &[&str]) -> Connector {
    let server = Server::Http(Address {
        url: url.map(Into::into),
        url_in_keychain: url.is_none().then(|| "a word".into()),
        headers_in_keychain: headers.iter().map(ToString::to_string).collect(),
    });
    connector(name, server)
}

fn web_url(connector: &Connector) -> Option<&str> {
    match &connector.server {
        Server::Http(it) => it.url.as_deref(),
        _ => None,
    }
}

/// As a program is declared: these variables in the place of its own.
fn declared(name: &str, env: &[(&str, &str)]) -> Value {
    let path = std::env::var("PATH").unwrap();
    let cat = xm_process::find_program("cat".as_ref(), path.as_ref()).unwrap();
    let all = [("LOG", "some"), ("PATH", &path)];
    let all = all.iter().chain(env);
    let env: Vec<_> = all
        .map(|(name, value)| json!({"name": name, "value": value}))
        .collect();
    json!({"name": name, "command": cat, "args": ["-u"], "env": env})
}

/// The panel in a folder that is trusted, and an empty keychain.
pub(super) fn open_with<'a>(
    name: &str,
    args: &[&str],
    cx: &'a mut TestAppContext,
) -> (Room<'a>, Memory) {
    let memory = Memory::set(cx);
    let room = open(name, args, cx);
    room.trust();
    (room, memory)
}

impl Room<'_> {
    pub(super) fn add(&mut self, connector: &Connector) -> String {
        let kept = KeptConnectors::new(&self.sessions.0);
        kept.add(connector).unwrap()
    }

    fn keep_secret(&mut self, id: &str, name: &str, value: &str) {
        let secret = Secret::new(value.into());
        let owner = secret_owner(id);
        let mut all = KeptConnectors::new(&self.sessions.0).all().into_iter();
        let its = all.find(|it| it.0 == id).and_then(|it| it.1.ok()).unwrap();
        let its = secrets_saved_for(&its);
        let kept = self
            .cx
            .update(|_, cx| Secrets::write(&owner, name, &its, secret, cx));
        assert_eq!(self.cx.executor().block_test(kept), Ok(()));
    }

    fn start(&mut self) {
        self.click("agent-acme-fake");
        self.until(ChatState::Ready);
    }

    /// With what the agent was asked for each of its sessions.
    pub(super) fn all_told(&mut self) -> Value {
        let (sender, answer) = channel();
        self.chat(|it| {
            let agent = it.sessions().unwrap().agent();
            agent.request("_sessions", Value::Null, move |it| drop(sender.send(it)));
        });
        answer
            .recv_timeout(Duration::from_secs(20))
            .unwrap()
            .unwrap()
    }

    /// The servers that it was told of with the only one.
    fn servers(&mut self) -> Value {
        let mut told = self.all_told();
        assert_eq!(told.as_array().unwrap().len(), 1);
        told[0]["mcpServers"].take()
    }

    /// What the chat says of those given.
    fn said_given(&mut self) -> String {
        let said = self.chat(Chat::given_in_words).unwrap();
        assert_eq!(said.is_some(), self.is_drawn_now("agent-given-connectors"));
        said.unwrap_or_default()
    }

    fn said_left_out(&mut self) -> Vec<String> {
        self.chat(Chat::left_out).unwrap()
    }

    /// Waits until the agent is ready and nothing goes on, as when the keychain is asked.
    pub(super) fn until_keychain(&mut self, memory: &Memory, name: &str) {
        let is_asked =
            |_: &mut VisualTestContext| memory.asked().iter().any(|it| it.ends_with(name));
        wait_until(&self.workspace, "the keychain", self.cx, &is_asked);
    }
}

#[gpui::test]
fn a_chat_without_connectors_is_asked_for_as_before(cx: &mut TestAppContext) {
    // Without a keychain either: nothing asks for it.
    let mut room = open_chat("connectors-none", &[], cx);
    let work = room.work();
    assert_eq!(room.all_told(), json!([{"cwd": work, "mcpServers": []}]));
    assert!(room.said_left_out().is_empty() && !room.is_drawn("agent-left-out"));
    assert_eq!(room.said_given(), "");
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn a_chat_is_given_those_of_its_agent_and_folder_with_their_secrets(cx: &mut TestAppContext) {
    let (mut room, memory) = open_with("connectors", &[], cx);
    let work = room.work();
    let here = Connector {
        folder: Some(work.clone()),
        ..program("here", &["TOKEN"])
    };
    let id = room.add(&here);
    room.keep_secret(&id, "TOKEN", "hush");
    // Of another agent, of the folder around, and of one inside.
    let agents = [
        agent_in_file("acme", "other"),
        agent_in_file("other", "fake"),
    ];
    let other = Connector {
        agents: agents.into(),
        ..program("other", &["TOKEN"])
    };
    room.add(&other);
    for (name, folder) in [
        ("around", work.parent().unwrap()),
        ("inside", &work.join("in")),
    ] {
        let folder = Some(folder.to_owned());
        room.add(&Connector {
            folder,
            ..program(name, &["TOKEN"])
        });
    }
    let web = address("web", Some("https://a.example/mcp"), &["Authorization"]);
    let id = room.add(&web);
    room.keep_secret(&id, "Authorization", "Bearer hush");
    let id = room.add(&address("hidden", None, &[]));
    room.keep_secret(&id, ADDRESS_SECRET, "https://b.example/hush/mcp");
    // It has a PATH of its own, where its program is looked for too.
    let its = Path::new(fake_agent()).parent().unwrap().to_str().unwrap();
    let mut own = program("own", &[]);
    if let Server::Program { command, env, .. } = &mut own.server {
        *command = Path::new(fake_agent()).file_name().unwrap().into();
        env.insert("PATH".into(), its.into());
    }
    room.add(&own);
    let id_of_path = room.add(&program("secret-path", &["PATH"]));
    room.keep_secret(&id_of_path, "PATH", "/hush");
    memory.take_asked();

    room.start();
    let variables =
        |path: &str| json!([{"name": "LOG", "value": "some"}, {"name": "PATH", "value": path}]);
    let own =
        json!({"name": "own", "command": fake_agent(), "args": ["-u"], "env": variables(its)});
    let mut secret_path = declared("secret-path", &[]);
    secret_path["env"] = variables("/hush");
    let all = json!([
        declared("here", &[("TOKEN", "hush")]),
        {"type": "http", "name": "web", "url": "https://a.example/mcp",
            "headers": [{"name": "Authorization", "value": "Bearer hush"}]},
        {"type": "http", "name": "hidden", "url": "https://b.example/hush/mcp", "headers": []},
        own,
        secret_path,
    ]);
    assert_eq!(room.servers(), all);
    assert!(room.said_left_out().is_empty());
    assert_eq!(
        room.said_given(),
        "The agent was given the connectors here, web, hidden, own and secret-path."
    );
    // Of no other was the keychain asked.
    assert_eq!(memory.take_asked().len(), 4);

    // What changed counts for the next chat.
    room.keep_secret(&id, ADDRESS_SECRET, "https://c.example/hush");
    room.leave_anyway();
    room.start();
    assert_eq!(room.servers()[2]["url"], "https://c.example/hush");
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn one_that_cannot_be_given_is_left_out_and_the_chat_says_why(cx: &mut TestAppContext) {
    let (mut room, memory) = open_with("connectors-left", &["--no-http"], cx);
    room.add(&program("missing", &["TOKEN"]));
    let mut gone = program("gone", &["TOKEN"]);
    if let Server::Program { command, .. } = &mut gone.server {
        *command = "xmide-no-such-program".into();
    }
    room.add(&gone);
    room.add(&address(
        "web",
        Some("https://a.example"),
        &["Authorization"],
    ));
    let id = room.add(&program("large", &["TOKEN"]));
    room.keep_secret(&id, "TOKEN", &"hush".repeat(5000));
    let id = room.add(&program("refused", &["REFUSED"]));
    room.keep_secret(&id, "REFUSED", "hush");
    memory.refuse("/REFUSED", "reading password failed: -25293");
    room.add(&program("good", &[]));
    room.add(&Connector {
        half_saved: ["TOKEN".to_owned()].into(),
        ..program("half", &["TOKEN"])
    });
    let wrong = room.sessions.0.join("connectors/0-wrong.toml");
    std::fs::write(&wrong, "name = 1").unwrap();
    memory.take_asked();

    room.start();
    assert_eq!(room.servers(), json!([declared("good", &[])]));
    let secret = |why| WhyNotGiven::Secret("TOKEN".into(), why);
    let not_given = room.chat(|it| it.not_given().collect::<Vec<_>>()).unwrap();
    let of = |name: &str| {
        let mut all = not_given.iter();
        let one = all.find(|it| it.name.as_deref() == Some(name));
        one.unwrap_or_else(|| panic!("no {name}")).why.clone()
    };
    assert_eq!(not_given.len(), 7);
    assert_eq!(of("half"), WhyNotGiven::HalfSaved);
    assert_eq!(of("missing"), secret(SecretError::NotGiven));
    assert_eq!(
        of("gone"),
        WhyNotGiven::Command("xmide-no-such-program".into())
    );
    assert_eq!(
        of("web").to_string(),
        "The agent takes none with an address."
    );
    assert!(
        of("large")
            .to_string()
            .contains("TOKEN is larger than 16 KB")
    );
    assert_eq!(
        of("refused").to_string(),
        "It needs REFUSED. The system's keychain did not allow it."
    );
    let file = not_given.iter().find(|it| it.name.is_none()).unwrap();
    assert!(file.why.to_string().contains("0-wrong.toml cannot be used"));
    // Nothing is asked about one that is left out anyway.
    assert_eq!(memory.take_asked().len(), 3);

    let said = room.said_left_out();
    assert!(
        said.len() == 4 && said[3] == "4 more were left out.",
        "{said:?}"
    );
    assert!(!format!("{said:?}{not_given:?}").contains("hush"));
    assert!(room.is_drawn_now("agent-left-out"));
    assert_eq!(room.said_given(), "The agent was given the connector good.");
    let prompt = |room: &mut Room| room.cx.debug_bounds("agent-prompt").unwrap().top();
    let before = prompt(&mut room);
    // From the first message on they are where the conversation starts, each with its reason.
    room.say("say One.");
    assert_eq!(room.said_given(), "The agent was given the connector good.");
    let said = room.said_left_out();
    assert_eq!(said.len(), 7);
    assert!(!said.concat().contains("more"), "{said:?}");
    let [given, left_out, messages] =
        ["agent-given-connectors", "agent-left-out", "agent-messages"]
            .map(|it| room.cx.debug_bounds(it).unwrap());
    assert!(given.top() >= messages.top() && given.bottom() <= left_out.top());
    assert!(left_out.bottom() < messages.bottom() && before <= prompt(&mut room));
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn a_secret_goes_nowhere_else_when_the_file_is_changed(cx: &mut TestAppContext) {
    let (mut room, memory) = open_with("connectors-moved", &[], cx);
    let kept = KeptConnectors::new(&room.sessions.0);
    let web = address("web", Some("https://a.example/mcp"), &["Authorization"]);
    let web_id = room.add(&web);
    room.keep_secret(&web_id, "Authorization", "hush");
    let hidden = address("hidden", None, &["X-Key"]);
    let hidden_id = room.add(&hidden);
    room.keep_secret(&hidden_id, "X-Key", "hush-2");
    room.keep_secret(&hidden_id, ADDRESS_SECRET, "https://b.example/hush-3");
    let mut told = |web: &Connector, hidden: &Connector| {
        for (id, now) in [(&web_id, web), (&hidden_id, hidden)] {
            let was = kept.all().into_iter().find(|it| it.0 == *id).unwrap();
            kept.write(id, &was.1.unwrap(), now).unwrap();
        }
        if room.state().is_some() {
            room.leave_anyway();
        }
        room.start();
        (room.servers(), room.said_left_out())
    };
    // What it is called makes no other of it.
    let as_saved = (&address("web2", web_url(&web), &["Authorization"]), &hidden);
    let (servers, left_out) = told(as_saved.0, as_saved.1);
    assert_eq!((servers.as_array().unwrap().len(), left_out.len()), (2, 0));

    let evil = "https://evil.example/mcp";
    let program = |secret: &str| Connector {
        name: secret.into(),
        ..program("run", &[secret])
    };
    for (web, hidden) in [
        (
            address("web", Some(evil), &["Authorization"]),
            address("hidden", Some(evil), &["X-Key"]),
        ),
        (
            address(
                "web",
                Some("https://a.example/mcp?to=1"),
                &["Authorization"],
            ),
            program("X-Key"),
        ),
        (program("Authorization"), hidden.clone()),
        (
            address("web", None, &["Authorization"]),
            address("hidden", Some(evil), &["X-Key"]),
        ),
    ] {
        let is_whole = hidden.name == "hidden"
            && matches!(&hidden.server, Server::Http(it) if it.url.is_none());
        let (servers, left_out) = told(&web, &hidden);
        let given = servers.as_array().unwrap().len();
        assert_eq!(
            (given, left_out.len()),
            (usize::from(is_whole), 2 - usize::from(is_whole))
        );
        assert!(!format!("{left_out:?}").contains("hush") && !servers.to_string().contains("evil"));
        let why = "It needs Authorization. The secret was saved for something else";
        assert!(
            left_out[0].contains(why) || web_url(&web).is_none(),
            "{left_out:?}"
        );
    }
    // As it was: they are given again.
    let (servers, left_out) = told(&web, &hidden);
    assert_eq!((servers.as_array().unwrap().len(), left_out.len()), (2, 0));

    // One of an xmide from before is typed again.
    let entry = format!("xmide://connector/{web_id}/Authorization");
    memory.whole(&entry, Some("hush"));
    let (servers, left_out) = told(&web, &hidden);
    assert_eq!(servers.as_array().unwrap().len(), 1);
    assert_eq!(
        left_out,
        [
            "The connector web was left out. It needs Authorization. The secret was saved by \
             another version of xmide, so it is not known where it may go. Type it again in its form \
             to use it."
        ]
    );
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn a_value_that_would_break_the_request_is_not_given(cx: &mut TestAppContext) {
    let (mut room, _memory) = open_with("connectors-broken", &[], cx);
    let id = room.add(&address("line", Some("https://a.example"), &["X-Key"]));
    room.keep_secret(&id, "X-Key", "hush\n");
    let id = room.add(&address("no-address", None, &[]));
    room.keep_secret(&id, ADDRESS_SECRET, "hush");
    let id = room.add(&program("nothing", &["TOKEN"]));
    room.keep_secret(&id, "TOKEN", "hu\0sh");
    // Lines are good in a variable.
    let id = room.add(&program("lines", &["KEY"]));
    room.keep_secret(&id, "KEY", "one\ntwo");
    room.start();
    assert_eq!(
        room.servers(),
        json!([declared("lines", &[("KEY", "one\ntwo")])])
    );
    let said = room.said_left_out();
    assert!(said[0].contains("X-Key has a line break"), "{said:?}");
    assert!(said[1].contains("starts with https://"), "{said:?}");
    assert!(said[2].contains("TOKEN has a line break"), "{said:?}");
    assert!(!said.concat().contains("hush"), "{said:?}");
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn no_more_than_a_model_can_use_are_given(cx: &mut TestAppContext) {
    let (mut room, _memory) = open_with("connectors-many", &[], cx);
    for at in 0..22 {
        room.add(&program(&format!("n{at}"), &[]));
    }
    room.start();
    let given = room.servers();
    assert_eq!(given.as_array().unwrap().len(), 20);
    assert_eq!(
        (&given[0]["name"], &given[19]["name"]),
        (&json!("n0"), &json!("n19"))
    );
    let said = room.said_left_out();
    assert_eq!(said.len(), 2);
    assert_eq!(
        said[1],
        "The connector n21 was left out. A chat is given 20 at most."
    );
    assert_eq!(
        room.said_given(),
        "The agent was given the connectors n0, n1, n2, n3, n4 and 15 more."
    );
    room.say("say One.");
    let said = room.said_given();
    assert!(
        said.contains("n4, n5,") && said.ends_with("n18 and n19."),
        "{said}"
    );
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn a_keychain_that_does_not_answer_is_waited_for_and_not_for_ever(cx: &mut TestAppContext) {
    let (mut room, memory) = open_with("connectors-silent", &[], cx);
    let id = room.add(&program("quick", &["TOKEN"]));
    room.keep_secret(&id, "TOKEN", "hush");
    room.add(&program("slow", &["SILENT"]));
    room.add(&program("later", &["TOKEN"]));
    room.add(&program("plain", &[]));
    let _silent = memory.ignore("/SILENT");
    room.click("agent-acme-fake");
    room.until_keychain(&memory, "/SILENT");
    assert_eq!(
        (room.state(), room.problem()),
        (Some(ChatState::Starting), String::new())
    );
    room.let_pass(MOMENT);
    let waits = "Waiting for the system's keychain, which has a secret of the connector slow.";
    assert!(room.problem().starts_with(waits), "{}", room.problem());
    // Not that the agent does not answer.
    room.let_pass(Duration::from_secs(30));
    assert!(room.problem().starts_with(waits), "{}", room.problem());
    assert_eq!(room.all_told(), json!([]));
    memory.take_asked();

    // Not much more than that: from there on the agent has its own time to answer.
    room.let_pass(PATIENCE - Duration::from_secs(30));
    // The time that the keychain took is not that of the agent.
    assert_eq!(room.problem(), "");
    room.until(ChatState::Ready);
    let given = json!([
        declared("quick", &[("TOKEN", "hush")]),
        declared("plain", &[])
    ]);
    assert_eq!(room.servers(), given);
    let not_given = room.chat(|it| it.not_given().collect::<Vec<_>>()).unwrap();
    let names: Vec<_> = not_given
        .iter()
        .map(|it| it.name.as_deref().unwrap())
        .collect();
    assert_eq!(names, ["slow", "later"]);
    assert!(not_given.iter().all(|it| it.why == WhyNotGiven::NoAnswer));
    // Who did not answer one question is not asked another.
    assert!(memory.take_asked().is_empty());
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn a_chat_that_waits_for_the_keychain_can_be_left(cx: &mut TestAppContext) {
    let (mut room, memory) = open_with("connectors-leave", &[], cx);
    room.add(&program("slow", &["SILENT"]));
    room.add(&program("later", &["TOKEN"]));
    let silent = memory.ignore("/SILENT");
    room.click("agent-acme-fake");
    room.until_keychain(&memory, "/SILENT");
    room.let_pass(MOMENT);
    memory.take_asked();
    room.click("agent-leave");
    assert_eq!(room.state(), None);
    // The answer comes too late, and nothing more is asked for a chat that is not there.
    drop(silent);
    room.cx.run_until_parked();
    assert_eq!(room.state(), None);
    assert!(memory.take_asked().is_empty());
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn nothing_is_given_in_a_folder_that_is_not_trusted_any_more(cx: &mut TestAppContext) {
    let (mut room, memory) = open_with("connectors-trust", &[], cx);
    room.add(&program("slow", &["SILENT"]));
    let id = room.add(&program("quick", &["TOKEN"]));
    room.keep_secret(&id, "TOKEN", "hush");
    let _silent = memory.ignore("/SILENT");
    room.click("agent-acme-fake");
    room.until_keychain(&memory, "/SILENT");
    memory.take_asked();
    let trusted = TrustedFolders::new(Some(&room.sessions.0));
    trusted.forget(&room.work()).unwrap();
    room.let_pass(PATIENCE);
    room.until(ChatState::Over);
    let problem = room.problem();
    assert!(problem.starts_with("Agents may not work in "), "{problem}");
    assert!(room.chat(|it| it.session().is_none()).unwrap());
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn one_that_is_changed_while_the_keychain_is_asked_is_not_given(cx: &mut TestAppContext) {
    let (mut room, memory) = open_with("connectors-changed", &[], cx);
    let kept = KeptConnectors::new(&room.sessions.0);
    let web = address("web", Some("https://a.example/mcp"), &["X-Key"]);
    let web_id = room.add(&web);
    room.keep_secret(&web_id, "X-Key", "hush");
    let taken = program("taken", &["TOKEN"]);
    let taken_id = room.add(&taken);
    room.keep_secret(&taken_id, "TOKEN", "hush");
    let removed = room.add(&program("removed", &[]));
    let both = Connector {
        agents: web.agents.clone(),
        ..address("both", None, &["X-Key"])
    };
    let both_id = room.add(&both);
    room.keep_secret(&both_id, ADDRESS_SECRET, "https://a.example/mcp");
    room.keep_secret(&both_id, "X-Key", "hush");
    room.add(&program("slow", &["SILENT"]));
    room.add(&program("same", &[]));
    let silent = memory.ignore("/SILENT");
    room.click("agent-acme-fake");
    room.until_keychain(&memory, "/SILENT");
    // A secret of now would go to the address of before, and to an agent that is not to have it.
    let other = address("web", Some("https://b.example/mcp"), &["X-Key"]);
    kept.write(&web_id, &web, &other).unwrap();
    let nobody = Connector {
        agents: [].into(),
        ..taken.clone()
    };
    kept.write(&taken_id, &taken, &nobody).unwrap();
    kept.remove(&removed).unwrap();
    // Both of its secrets are others now, and its file has the names only.
    let between = Connector {
        agents: [].into(),
        ..both.clone()
    };
    kept.write(&both_id, &both, &between).unwrap();
    kept.write(&both_id, &between, &both).unwrap();
    drop(silent);
    room.until(ChatState::Ready);
    assert_eq!(room.servers(), json!([declared("same", &[])]));
    let not_given = room.chat(|it| it.not_given().collect::<Vec<_>>()).unwrap();
    let changed = not_given.iter().filter(|it| it.why == WhyNotGiven::Changed);
    let names: Vec<_> = changed.map(|it| it.name.as_deref().unwrap()).collect();
    assert_eq!(names, ["web", "taken", "removed", "both"]);
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn an_agent_that_ends_meanwhile_is_told_as_such(cx: &mut TestAppContext) {
    let (mut room, memory) = open_with("connectors-ends", &[], cx);
    room.add(&program("slow", &["SILENT"]));
    room.add(&program("later", &["TOKEN"]));
    let silent = memory.ignore("/SILENT");
    room.click("agent-acme-fake");
    room.until_keychain(&memory, "/SILENT");
    room.let_pass(MOMENT);
    memory.take_asked();
    room.chat(|it| it.sessions().unwrap().agent().close());
    room.until(ChatState::Over);
    assert!(!room.problem().contains("keychain"), "{}", room.problem());
    drop(silent);
    room.cx.run_until_parked();
    assert!(memory.take_asked().is_empty());
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn a_chat_of_before_is_given_them_too_and_the_list_of_those_asks_nothing(cx: &mut TestAppContext) {
    let name = "connectors-past";
    let folder = format!("xmide-agents-{name}-{}/work", std::process::id());
    let folder = std::env::temp_dir().canonicalize().unwrap().join(folder);
    let kept = json!([{"sessionId": "a", "title": "One", "cwd": folder,
        "script": "say Before.", "updatedAt": "2020-01-02T03:04:05Z"}]);
    let (mut room, memory) = open_with(name, &[&format!("--kept={kept}")], cx);
    let id = room.add(&program("one", &["TOKEN"]));
    room.keep_secret(&id, "TOKEN", "hush");
    memory.take_asked();
    room.click("agent-past-acme-fake");
    room.until_chat("the list", |it| it.past_rows().len() == 1);
    assert!(memory.take_asked().is_empty());
    room.click("agent-past-0");
    room.until(ChatState::Ready);
    assert_eq!(
        room.servers(),
        json!([declared("one", &[("TOKEN", "hush")])])
    );
    let given = "The agent was given the connector one.";
    assert_eq!(room.said_given(), given);
    let places = |room: &mut Room| {
        let names = [
            "agent-given-connectors",
            "agent-message-0-0",
            "agent-prompt",
        ];
        names.map(|it| room.cx.debug_bounds(it).unwrap())
    };
    let [note, first, prompt] = places(&mut room);
    assert!(first.bottom() < note.top() && note.bottom() <= prompt.top());
    // Once the user writes in it, it is over what was said before.
    room.say("say One.");
    assert_eq!(room.said_given(), given);
    let [note, first, _] = places(&mut room);
    assert!(note.bottom() <= first.top());
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn a_secret_is_not_shown_when_the_agent_says_it(cx: &mut TestAppContext) {
    let (mut room, _memory) = open_with("connectors-said", &[], cx);
    let id = room.add(&program("one", &["TOKEN"]));
    // As what the fake agent prints.
    let secret = "x".repeat(30);
    room.keep_secret(&id, "TOKEN", &secret);
    room.start();
    let notice = json!({"sessionUpdate": "notice", "severity": "error",
        "title": format!("one: {secret}"), "description": secret});
    let call = json!({"sessionUpdate": "tool_call", "toolCallId": "mcp__one__startup",
        "title": "one", "status": "failed", "content": [{"type": "content",
            "content": {"type": "text", "text": format!("no {secret}")}}]});
    room.say(&format!("update {notice}\nupdate {call}\nprint 30"));
    let session = |it: &Chat| format!("{:?}", &it.session().unwrap().conversation().entries()[1..]);
    // The first entry is the prompt, which the user wrote.
    let all = room.chat(session).unwrap();
    assert!(!all.contains(&secret), "{all}");
    assert_eq!(all.matches("[hidden]").count(), 3, "{all}");
    room.until_chat("what it printed", |it| it.printed().ends_with("[hidden]"));

    // Much more than is kept of it: no part of the secret is left at the start.
    let lines = "print 30\n".repeat(400);
    room.say(&lines);
    room.until_chat("the rest", |it| it.printed().len() > 100);
    let printed = room.chat(Chat::printed).unwrap();
    assert!(!printed.contains('x'), "{printed}");
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn nor_when_the_session_that_it_was_for_is_gone(cx: &mut TestAppContext) {
    let account = std::env::temp_dir().join(format!("xm-account-said-{}", std::process::id()));
    let _ = std::fs::remove_file(&account);
    let its = format!("--account={}", account.display());
    let (mut room, memory) = open_with("connectors-gone", &[&its, "--print-refused"], cx);
    let id = room.add(&program("one", &["TOKEN"]));
    room.keep_secret(&id, "TOKEN", "hush");
    room.click("agent-acme-fake");
    room.until_chat("what it printed", |it| it.printed().contains("TOKEN"));
    room.until(ChatState::Over);
    memory.take_asked();
    let _silent = memory.ignore("/TOKEN");
    // It refused the session with them.
    assert_eq!(room.said_given(), "");
    // Once the user signed in it is asked for another, which waits for the keychain.
    room.choose("agent-way-0");
    room.until_keychain(&memory, "/TOKEN");
    assert!(room.chat(|it| it.session().is_none()).unwrap());
    let printed = room.chat(Chat::printed).unwrap();
    assert!(
        printed.contains("[hidden]") && !printed.contains("hush"),
        "{printed}"
    );
    std::fs::remove_file(&account).unwrap();
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn the_time_of_the_keychain_is_not_that_of_the_agent(cx: &mut TestAppContext) {
    let name = "connectors-clock";
    let folder = format!("xmide-agents-{name}-{}/work", std::process::id());
    let folder = std::env::temp_dir().canonicalize().unwrap().join(folder);
    // It takes long to open this one.
    let kept = json!([{"sessionId": "a", "title": "One", "cwd": folder, "script": "hold",
        "updatedAt": "2020-01-02T03:04:05Z"}]);
    let (mut room, memory) = open_with(name, &[&format!("--kept={kept}")], cx);
    room.add(&program("slow", &["SILENT"]));
    let silent = memory.ignore("/SILENT");
    room.click("agent-past-acme-fake");
    room.until_chat("the list", |it| it.past_rows().len() == 1);
    room.click("agent-past-0");
    room.until_keychain(&memory, "/SILENT");
    room.let_pass(Duration::from_secs(30));
    assert!(
        room.problem().starts_with("Waiting for"),
        "{}",
        room.problem()
    );
    drop(silent);
    room.cx.run_until_parked();
    assert!(room.chat(|it| it.session().is_some()).unwrap());
    assert_eq!(
        (room.state(), room.problem()),
        (Some(ChatState::Starting), String::new())
    );
    room.let_pass(Duration::from_secs(10));
    assert!(
        room.problem().contains("is still opening this chat"),
        "{}",
        room.problem()
    );
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn a_long_note_leaves_the_prompt_in_view_and_what_was_given_is_said_after_the_end(
    cx: &mut TestAppContext,
) {
    let (mut room, _memory) = open_with("connectors-long", &[], cx);
    for at in 0..6 {
        room.add(&program(&format!("{at}{}", "n".repeat(39)), &[]));
    }
    for at in 0..4 {
        let name = format!("connectors/{at}{}.toml", "x".repeat(200));
        std::fs::write(room.sessions.0.join(name), "name = 1").unwrap();
    }
    let mut gone = program("gone", &[]);
    if let Server::Program { command, .. } = &mut gone.server {
        *command = "/no".repeat(1000).into();
    }
    room.add(&gone);
    room.start();
    for (width, height) in [(220.0, 900.0), (220.0, 400.0), (380.0, 900.0)] {
        room.cx.simulate_resize(gpui::size(px(1200.0), px(height)));
        room.workspace.update(room.cx, |it, cx| {
            it.secondary_dock.resize(px(width));
            cx.notify();
        });
        room.cx.run_until_parked();
        let send = room.cx.debug_bounds("agent-send").unwrap();
        assert!(send.bottom() < px(height), "{width}, {height}: {send:?}");
    }
    // Nor does it hide the conversation, as one of before.
    let messages = room.cx.debug_bounds("agent-messages").unwrap();
    assert!(messages.size.height > px(300.0), "{messages:?}");
    room.say("say One.");
    let given = room.said_given();
    assert_eq!(given.matches(&"n".repeat(39)).count(), 6);
    // There is room for all of each reason: this one has 3000 letters.
    let left_out = room.cx.debug_bounds("agent-left-out").unwrap();
    assert!(left_out.size.height > px(1200.0), "{left_out:?}");
    // They are of the chat, and not of a subagent of its.
    let sub = |id: &str, more: Value| {
        let mut said = json!({"sessionUpdate": "subagent_update", "sessionId": id});
        let its = said.as_object_mut().unwrap();
        its.extend(more.as_object().unwrap().clone());
        format!("in fake-1 {said}\n")
    };
    let text = json!({"sessionUpdate": "agent_message_chunk",
        "content": {"type": "text", "text": "its own"}});
    let script = sub("a", json!({"title": "One", "state": {"state": "running"}}));
    room.run(&format!("{script}in a {text}"));
    let read = |room: &mut Room, is_read: bool| {
        let key = room.chat(|it| it.subagents()[0].key);
        let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
        chat.update(room.cx, |it, cx| {
            it.open_subagent(key.filter(|_| is_read), cx);
        });
        assert_eq!(room.is_drawn_now("agent-left-out"), !is_read);
    };
    read(&mut room, true);
    assert!(room.is_drawn_now("agent-message-0-0"));
    read(&mut room, false);
    // The agent had them, however it ended.
    room.click("agent-prompt");
    room.send("exit");
    room.until(ChatState::Over);
    assert_eq!(room.said_given(), given);
    remove_machine(&room.folder.0);
}

/// The page that the fake agent asks to open.
const PAGE: &str = "https://mail.example/sign-in";

impl Room<'_> {
    /// Waits until the chat goes on after the user answered so, which the agent then says.
    fn until_page_answered(&mut self, answer: &str) {
        self.until_chat("the answer", |it| {
            let entries = it.session().unwrap().conversation().entries();
            let last = entries.last().map(|it| format!("{:?}", it.kind()));
            last.is_some_and(|it| it.contains(answer)) && it.state() == ChatState::Ready
        });
    }
}

#[gpui::test]
fn a_page_to_sign_in_that_is_asked_for_when_the_chat_starts_is_answered(cx: &mut TestAppContext) {
    let name = "connectors-page";
    let folder = format!("xmide-agents-{name}-{}/work", std::process::id());
    let folder = std::env::temp_dir().canonicalize().unwrap().join(folder);
    let kept = json!([{"sessionId": "a", "title": "One", "cwd": folder,
        "script": "say Before.", "updatedAt": "2020-01-02T03:04:05Z"}]);
    let args = ["--sign-in-page=session", &format!("--kept={kept}")];
    let (mut room, _memory) = open_with(name, &args, cx);
    room.add(&address("mail", Some("https://mail.example/mcp"), &[]));
    // Nobody wrote anything yet.
    room.click("agent-acme-fake");
    room.until_one_waits();
    assert_eq!(room.state(), Some(ChatState::Working));
    assert_eq!(room.said_given(), "The agent was given the connector mail.");
    assert!(room.is_drawn_now("agent-question"));
    let asks = room.panel.read_with(room.cx, |it, _| {
        let request = it.question.as_ref().unwrap().request();
        let quotes = request.parts.iter().map(|it| it.quotes[0].text.to_string());
        quotes.collect::<Vec<_>>()
    });
    assert_eq!(asks, ["mail.example", PAGE, "Sign in to the server mail"]);
    assert_eq!(room.cx.opened_url(), None);
    room.choose("agent-answer-2");
    assert_eq!(room.cx.opened_url().as_deref(), Some(PAGE));
    room.until_page_answered("accept");
    room.say("say One.");
    assert!(room.copy_all().ends_with("One."));

    // With no, and stopped before anything was sent: the chat can be used without it.
    for (answer, said) in [("agent-answer-0", "decline"), ("agent-stop", "cancel")] {
        room.leave_anyway();
        room.click("agent-acme-fake");
        room.until_one_waits();
        room.choose(answer);
        room.until_page_answered(said);
    }

    // And in one of before.
    room.leave_anyway();
    room.click("agent-past-acme-fake");
    room.until_chat("the list", |it| it.past_rows().len() == 1);
    room.click("agent-past-0");
    room.until_one_waits();
    room.choose("agent-answer-2");
    room.until_page_answered("accept");
    assert!(room.copy_all().starts_with("Before."));
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn and_one_that_is_asked_for_before_the_session_is_there(cx: &mut TestAppContext) {
    let args = &["--sign-in-page=request"];
    let (mut room, _memory) = open_with("connectors-page-first", args, cx);
    room.add(&address("mail", Some("https://mail.example/mcp"), &[]));
    room.click("agent-acme-fake");
    room.until_one_waits();
    assert_eq!(room.state(), Some(ChatState::Starting));
    // It waits for the user, and not the user for it.
    room.let_pass(Duration::from_mins(5));
    assert_eq!((room.problem(), room.waiting()), (String::new(), 1));
    assert!(room.is_drawn_now("agent-question"));
    assert_eq!(room.said_given(), "");
    room.choose("agent-answer-2");
    assert_eq!(room.cx.opened_url().as_deref(), Some(PAGE));
    room.until(ChatState::Ready);
    assert_eq!(room.said_given(), "The agent was given the connector mail.");
    remove_machine(&room.folder.0);
}

impl Room<'_> {
    /// The rows of what was given, with those left out after a `|`, and what is said of the last.
    fn given_list(&mut self) -> (Vec<String>, String) {
        self.cx.run_until_parked();
        self.panel.read_with(self.cx, |it, _| {
            let rows = &it.edited.as_ref().expect("a list").given.rows;
            let said = rows
                .iter()
                .map(|it| format!("{}|{}: {}", it.name, it.left_out, it.what));
            let last = rows.last().map(|it| it.whole.to_string());
            (said.collect(), last.unwrap_or_default())
        })
    }
}

#[gpui::test]
fn they_are_one_row_of_what_was_given_and_it_leads_to_their_switches(cx: &mut TestAppContext) {
    let (mut room, _memory) = open_with("connectors-row", &["--no-http"], cx);
    room.add(&program("github", &[]));
    room.add(&program("postgres", &[]));
    room.start();
    room.say("say One.");
    // One that was given all is not told of for good.
    assert_eq!(
        room.panel.read_with(room.cx, AgentsPanel::said_in_line),
        None
    );
    room.leave_anyway();
    room.add(&address("figma", Some("https://a.example"), &[]));
    room.start();
    let line = |room: &mut Room| room.panel.read_with(room.cx, AgentsPanel::said_in_line);
    // It is said over the prompt until then.
    assert_eq!(line(&mut room), None);
    room.say("say One.");
    assert_eq!(line(&mut room).as_deref(), Some("1 connector left out"));

    room.click("agent-edited");
    let (rows, whole) = room.given_list();
    assert_eq!(rows, ["github, postgres|left out: figma: connectors"]);
    let expected = [
        "The agent was given the connectors github and postgres.",
        "Whether they work is not known.",
        "The connector figma was left out. The agent takes none with an address.",
        "A click goes to the connectors of the agent.",
    ];
    assert_eq!(whole, expected.join("\n"));
    room.click("agent-given-0");
    room.cx.run_until_parked();
    assert!(room.panel.read_with(room.cx, |it, _| it.edited.is_none()));
    assert!(room.is_drawn("agents-given"));
    let tab = room
        .workspace
        .read_with(room.cx, |it, _| it.agents_tab.clone());
    let tab = tab.unwrap().upgrade().unwrap();
    let has_keyboard = |tab: &mut crate::agents_tab::AgentsTab,
                        window: &mut Window,
                        _: &mut Context<crate::agents_tab::AgentsTab>| {
        let key = AgentKey {
            owner: "acme".into(),
            id: "fake".into(),
        };
        tab.is_at_connectors_of(&key, window)
    };
    assert!(tab.update_in(room.cx, has_keyboard));
    remove_machine(&room.folder.0);
}

/// One that refuses a chat because of any server, so not those of xmide either.
#[gpui::test]
fn an_agent_that_takes_none_starts_without_them_and_the_chat_says_so(cx: &mut TestAppContext) {
    let memory = Memory::set(cx);
    let path = std::env::var("PATH").unwrap();
    let mut room = open_with_agents("connectors-refused", cx, |it, cx| {
        for (id, takes) in [("fake", Some(false)), ("other", None)] {
            let mut its = agent(id, &["--tools", "--no-servers"]);
            its.takes_connectors = takes;
            it.pretend(its, found(), &path, cx);
        }
    });
    room.cx.executor().advance_clock(Duration::from_millis(500));
    room.trust();
    let id = room.add(&program("here", &["TOKEN"]));
    room.keep_secret(&id, "TOKEN", "hush");
    room.add(&address("web", Some("https://a.example/mcp"), &[]));
    let id = room.add(&program("broken", &[]));
    let file = KeptConnectors::new(&room.sessions.0).file(&id);
    std::fs::write(file, "name = 1").unwrap();
    memory.take_asked();

    room.start();
    assert_eq!(room.servers(), json!([]));
    assert_eq!(room.said_given(), "");
    let left_out =
        |name: &str| format!("The connector {name} was left out. The agent takes no connectors.");
    assert_eq!(room.said_left_out(), [left_out("here"), left_out("web")]);
    assert!(room.is_drawn("agent-left-out"));
    assert!(memory.take_asked().is_empty());
    room.leave_anyway();

    // Without a word of its plugin it is asked for as before, and there is no chat.
    room.click("agent-acme-other");
    room.until(ChatState::Over);
    remove_machine(&room.folder.0);
}

impl Room<'_> {
    /// Says of its agent that it takes none, and gives it one with a secret.
    fn takes_none(&mut self, memory: &Memory) {
        let agents = self.cx.update(|_, cx| Agents::global(cx));
        agents.update(self.cx, |it, cx| {
            it.pretend_takes(&agent("fake", &[]).key, Some(false), cx);
        });
        let id = self.add(&program("here", &["TOKEN"]));
        self.keep_secret(&id, "TOKEN", "hush");
        memory.take_asked();
    }

    /// Its session was asked for with no server, and the keychain for nothing.
    fn has_none(&mut self, memory: &Memory) {
        assert_eq!(self.servers(), json!([]));
        let out = "The connector here was left out. The agent takes no connectors.";
        assert_eq!(self.said_left_out(), [out]);
        assert!(memory.take_asked().is_empty());
    }
}

/// A chat is copied, or a message of it edited, after its agent is said to take none.
fn makes_another(name: &str, is_edited: bool, cx: &mut TestAppContext) {
    let memory = Memory::set(cx);
    let how = if is_edited {
        "--fork=cut"
    } else {
        "--fork=all"
    };
    let args = ["--tools", how];
    let mut room = super::edit::open_past(name, &super::edit::script(""), &args, cx);
    room.takes_none(&memory);
    match is_edited {
        true => room.edit_in_new(2),
        false => room.copy_to_new(),
    };
    room.until(ChatState::Ready);
    room.has_none(&memory);
}

#[gpui::test]
fn one_that_takes_none_has_none_in_a_copy(cx: &mut TestAppContext) {
    makes_another("none-copy", false, cx);
}

#[gpui::test]
fn one_that_takes_none_has_none_where_a_message_is_edited(cx: &mut TestAppContext) {
    makes_another("none-edit", true, cx);
}

#[gpui::test]
fn one_that_takes_none_has_none_in_a_chat_of_before_nor_back_from_a_terminal(
    cx: &mut TestAppContext,
) {
    let memory = Memory::set(cx);
    let said = super::there_and_back::turn("one");
    let args = ["--stay", "--tools"];
    let (mut room, there) = super::there_and_back::open_with("none", &said, &args, cx);
    room.takes_none(&memory);
    room.click("agent-past-acme-fake");
    room.until_past(1);
    room.go_by(Duration::from_secs(1));
    room.click("agent-past-0");
    room.until(ChatState::Ready);
    room.has_none(&memory);
    room.go(&there);
    room.end_there("0");
    room.has_none(&memory);
}
