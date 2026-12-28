//! The user's own servers, as the fake agent of `../fake_agent/` is told of them when it is asked
//! for a session, and what it says when it cannot use them.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use serde_json::{Value, json};
use xm_agents::{
    AddressKind, AgentEvent, AgentSpec, Content, Failure, Given, LeftOut, News, Reached,
    SessionKey, SessionState, Sessions, Tool, ToolSet, UserServer, WhyLeftOut,
};

const WAIT: Duration = Duration::from_secs(20);

/// Values that JSON writes in another way, one that is two words, and one that is one letter.
const SECRETS: [&str; 3] = ["hush\"h\\u\u{e9}sh", "Bearer to-ken", "7"];

struct Owner {
    sessions: Sessions,
    news: Receiver<News>,
}

fn folder() -> PathBuf {
    let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("user-servers");
    std::fs::create_dir_all(&folder).unwrap();
    folder.canonicalize().unwrap()
}

/// The fake agent. It keeps a session of before.
fn start(arguments: &[&str]) -> Owner {
    let kept = json!([{"sessionId": "a", "title": "A", "cwd": folder()}]);
    let mut args = vec![format!("--kept={kept}")];
    args.extend(arguments.iter().map(ToString::to_string));
    let spec = AgentSpec {
        program: env!("CARGO_BIN_EXE_xm-agents-fake-agent").into(),
        args,
        cwd: folder(),
        ..AgentSpec::default()
    };
    let (sender, news) = channel();
    let sessions = Sessions::start(&spec, move |news| {
        let _ = sender.send(news);
    });
    Owner {
        sessions: sessions.expect("the fake agent starts"),
        news,
    }
}

fn address(name: &str, kind: AddressKind) -> UserServer {
    let headers = vec![("Authorization".into(), SECRETS[1].into())];
    let url = "https://a.example/mcp".into();
    UserServer {
        name: name.into(),
        reached: Reached::Address { kind, url, headers },
    }
}

/// Two sets, and five servers: a program, one of each kind of address, and two with a name
/// that is there already, of the first and of a set.
fn given() -> Given {
    let set = |name: &str| ToolSet {
        name: name.into(),
        tools: vec![Tool {
            name: "look".into(),
            title: "Look".into(),
            description: "For the tests".into(),
            input: json!({"type": "object"}),
            only_reads: true,
        }],
    };
    let program = UserServer {
        name: "my files".into(),
        reached: Reached::Program {
            command: "/bin/files".into(),
            args: vec!["--all".into()],
            env: vec![
                ("TOKEN".into(), SECRETS[0].into()),
                ("DEBUG".into(), SECRETS[2].into()),
            ],
        },
    };
    let servers = vec![
        program,
        address("web", AddressKind::Http),
        address("old", AddressKind::Sse),
        address("My_Files", AddressKind::Http),
        address("Look", AddressKind::Http),
    ];
    Given {
        tools: vec![set("look"), set("early")],
        servers,
    }
}

impl Owner {
    /// What is printed of all that comes until `is_so`.
    fn until(&mut self, is_so: impl Fn(&Sessions) -> bool) -> String {
        let mut printed = String::new();
        while !is_so(&self.sessions) {
            let news = self.news.recv_timeout(WAIT).expect("something comes");
            printed += &format!("{news:?}\n");
            self.sessions.receive(news);
        }
        printed
    }

    /// Asks for a new session, or for the one of before. What was printed until it was answered.
    fn ask(&mut self, is_new: bool) -> (SessionKey, String) {
        let key = if is_new {
            self.sessions.create_with_tools(&folder(), given())
        } else {
            let ready = |event| matches!(event, Some(AgentEvent::Ready));
            while !ready(self.sessions.receive(self.news.recv_timeout(WAIT).unwrap())) {}
            assert!(self.sessions.list_past(&folder()));
            self.until(|it| !it.past().is_asking());
            let past = self.sessions.past().found()[0].clone();
            self.sessions.open_past(&past, given()).expect("it can")
        };
        let printed = self.until(|it| it.get(key).unwrap().state() != SessionState::Starting);
        (key, printed)
    }

    /// The servers that the agent was told of with the only session.
    fn declared(&self) -> Value {
        let (sender, answer) = channel();
        let agent = self.sessions.agent();
        agent.request("_sessions", Value::Null, move |result| {
            let _ = sender.send(result);
        });
        let sessions = answer.recv_timeout(WAIT).unwrap().unwrap();
        sessions[0]["mcpServers"].clone()
    }
}

#[test]
fn servers_are_declared_beside_the_tools_of_xmide_and_what_is_not_taken_is_told() {
    let sse = LeftOut {
        name: "old".into(),
        why: WhyLeftOut::Kind(AddressKind::Sse),
    };
    let same = LeftOut {
        name: "My_Files".into(),
        why: WhyLeftOut::SameName("my files".into()),
    };
    let of_set = LeftOut {
        name: "Look".into(),
        why: WhyLeftOut::SameName("look".into()),
    };
    let http = |name: &str| LeftOut {
        name: name.into(),
        why: WhyLeftOut::Kind(AddressKind::Http),
    };
    let headers = json!([{"name": "Authorization", "value": SECRETS[1]}]);
    let web = json!({"type": "http", "name": "web", "url": "https://a.example/mcp",
        "headers": headers});
    let old = json!({"type": "sse", "name": "old", "url": "https://a.example/mcp",
        "headers": headers});
    let mut look = web.clone();
    look["name"] = "Look".into();
    let files = json!({"name": "my files", "command": "/bin/files", "args": ["--all"],
        "env": [{"name": "TOKEN", "value": SECRETS[0]}, {"name": "DEBUG", "value": SECRETS[2]}]});
    for (arguments, expected, left_out) in [
        (
            &["--tools", "--sse"][..],
            vec![&files, &web, &old],
            vec![same.clone(), of_set.clone()],
        ),
        (
            &["--tools"],
            vec![&files, &web],
            vec![sse.clone(), same.clone(), of_set],
        ),
        // One that does not take the tools of xmide is given the others all the same.
        (&[], vec![&files, &web, &look], vec![sse.clone(), same]),
        (
            &["--no-http"],
            vec![&files],
            vec![http("web"), sse, http("My_Files"), http("Look")],
        ),
    ] {
        for how in [Some(true), Some(false), None] {
            // A new one, or one of before that is loaded, or resumed.
            let mut arguments = arguments.to_vec();
            arguments.extend(how.is_none().then_some("--resume"));
            let mut owner = start(&arguments);
            let (key, printed) = owner.ask(how == Some(true));
            let session = owner.sessions.get(key).unwrap();
            assert_eq!(session.state(), SessionState::Idle, "{printed}");
            assert_eq!(session.left_out(), left_out);
            let names: Vec<_> = expected.iter().map(|it| it["name"].clone()).collect();
            assert_eq!(json!(session.told_servers()), json!(names));
            let declared = owner.declared();
            let mut declared = declared.as_array().unwrap().iter();
            if arguments.contains(&"--tools") {
                // In the order that they were given in.
                for name in ["look", "early"] {
                    let of_xmide = declared.next().unwrap();
                    let id = &of_xmide["serverId"];
                    assert!(id.as_str().unwrap().starts_with(&format!("{name}:")));
                    let expected = json!({"type": "acp", "name": name, "serverId": id});
                    assert_eq!(*of_xmide, expected);
                }
            }
            assert_eq!(declared.collect::<Vec<_>>(), expected);
        }
    }
}

#[test]
fn an_error_says_no_value_that_the_agent_was_given() {
    for how in [Some(true), Some(false), None] {
        let mut arguments = vec!["--quote"];
        arguments.extend(how.is_none().then_some("--resume"));
        let mut owner = start(&arguments);
        let (key, printed) = owner.ask(how == Some(true));
        let failure = owner.sessions.get(key).unwrap().failure().unwrap();
        let Failure::Refused(error) = failure else {
            panic!("{failure:?}");
        };
        assert!(error.message.starts_with(
            "cannot use [hidden] and [hidden] and [hidden] and [hidden] of [{\"name\":\"my files\""
        ));
        let data = error.data.as_ref().unwrap();
        assert_eq!(
            data["servers"][0]["env"][1],
            json!({"name": "DEBUG", "value": "[hidden]"})
        );
        assert_eq!(data["servers"][1]["headers"][0]["value"], "[hidden]");
        // Also what came was printed without them.
        for all in [printed, format!("{failure:?} {failure} {data}")] {
            assert!(all.contains("[hidden]"));
            for part in ["hush", "to-ken", "sh\\\"", "\"7", "7\\\""] {
                assert!(!all.contains(part), "{part} in {all}");
            }
        }
    }
}

#[test]
fn what_is_refused_later_in_the_session_says_none_either() {
    let options = json!({"modes": {"currentModeId": "ask", "availableModes":
        [{"id": "ask", "name": "Ask"}, {"id": "do", "name": "Do"}]}});
    let mut owner = start(&["--quote-later", &format!("--options={options}")]);
    let (key, _) = owner.ask(true);
    assert!(
        owner
            .sessions
            .prompt(key, vec![Content::Text("hello".into())])
    );
    let mut printed = owner.until(|it| it.get(key).unwrap().last_answer().is_some());
    let session = owner.sessions.get(key).unwrap();
    printed += &format!("{:?}", session.last_answer());
    let mode = session.options().iter().next().unwrap().id.clone();
    assert!(owner.sessions.set_option(key, &mode, "do"));
    let refusal = |it: &Sessions| it.get(key).unwrap().options().refusal().cloned();
    printed += &owner.until(|it| refusal(it).is_some());
    printed += &format!("{:?}", refusal(&owner.sessions));
    assert_eq!(printed.matches("cannot use [hidden] and").count(), 4);
    for part in ["hush", "to-ken"] {
        assert!(!printed.contains(part), "{part} in {printed}");
    }
}
