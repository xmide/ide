//! A session is forked before a message of the user, with the fake agent of `../fake_agent/`. As each
//! chat has a process of its own, the copy is made by another one than that of the first session.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use serde_json::{Value, json};
use xm_agents::{
    AgentEvent, AgentSpec, Change, Content, EntryKind, Failure, ForkPoint, Given, MessageKind,
    News, Reached, SessionKey, SessionState, Sessions, Tool, ToolSet, UserServer,
};

const WAIT: Duration = Duration::from_secs(20);

struct Owner {
    sessions: Sessions,
    news: Receiver<News>,
}

fn folder(name: &str) -> PathBuf {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("fork-{name}"));
    std::fs::create_dir_all(&folder).unwrap();
    folder.canonicalize().unwrap()
}

/// What the agent says of one that it keeps when it is opened: three messages of the user, and the
/// place before each but the first. The name of a place is how many lines are before it.
fn script() -> String {
    let lines = [
        said("user", "u0", "first"),
        said("agent", "m0", "one"),
        said("user", "u1", "second"),
        place(
            "2",
            json!({"type": "user_message", "messageId": "u1", "position": "before"}),
        ),
        said("agent", "m1", "two"),
        child(),
        said("user", "u2", "third"),
        place(
            "6",
            json!({"type": "user_message", "messageId": "u2", "position": "before"}),
        ),
        said("agent", "m2", "three"),
    ];
    lines.concat()
}

fn update(said: &Value) -> String {
    format!("update {said}\n")
}

fn said(who: &str, id: &str, text: &str) -> String {
    let content = json!({"type": "text", "text": text});
    let kind = format!("{who}_message_chunk");
    update(&json!({"sessionUpdate": kind, "messageId": id, "content": content}))
}

fn place(id: &str, anchor: Value) -> String {
    update(&json!({"sessionUpdate": "cursor_update", "cursorId": id,
        "capabilities": {"fork": {}}, "anchor": anchor}))
}

/// The place after this message of the agent.
fn place_after(id: &str, message: &str) -> String {
    let anchor = json!({"type": "agent_message", "messageId": message, "position": "after"});
    place(id, anchor)
}

fn child() -> String {
    update(&json!({"sessionUpdate": "subagent_update", "sessionId": "helper"}))
}

/// The fake agent, that keeps the session `a`, or `fake-1`, which another one is making.
fn started(script: &str, arguments: &[&str]) -> Owner {
    let folder = folder("agent");
    let kept = ["a", "fake-1"].map(|it| json!({"sessionId": it, "cwd": folder, "script": script}));
    let mut args = vec![format!("--kept={}", json!(kept))];
    args.extend(arguments.iter().map(ToString::to_string));
    let spec = AgentSpec {
        program: env!("CARGO_BIN_EXE_xm-agents-fake-agent").into(),
        args,
        cwd: folder,
        subagents: true,
        ..AgentSpec::default()
    };
    let (sender, news) = channel();
    let sessions = Sessions::start(&spec, move |news| {
        let _ = sender.send(news);
    });
    let mut owner = Owner {
        sessions: sessions.expect("the fake agent starts"),
        news,
    };
    while !matches!(owner.receive(), Some(AgentEvent::Ready)) {}
    owner
}

/// One where `a` is open.
fn opened(script: &str, arguments: &[&str]) -> (Owner, SessionKey) {
    let mut owner = started(script, arguments);
    assert!(owner.sessions.list_past(&folder("agent")));
    owner.until(|it| !it.past().is_asking());
    let past = owner.sessions.past().found()[0].clone();
    let key = owner.sessions.open_past(&past, Vec::new()).expect("it can");
    owner.until_state(key, SessionState::Idle);
    (owner, key)
}

impl Owner {
    fn receive(&mut self) -> Option<AgentEvent> {
        let news = self.news.recv_timeout(WAIT);
        self.sessions
            .receive(news.expect("the agent does something"))
    }

    fn until(&mut self, is_so: impl Fn(&Sessions) -> bool) {
        while !is_so(&self.sessions) {
            self.receive();
        }
    }

    fn until_state(&mut self, key: SessionKey, state: SessionState) {
        self.until(|it| it.get(key).unwrap().state() == state);
    }

    fn prompt(&mut self, key: SessionKey, script: &str) {
        let content = vec![Content::Text(script.into())];
        assert!(self.sessions.prompt(key, content));
    }

    /// The messages, with who wrote each.
    fn lines(&self, key: SessionKey) -> Vec<String> {
        let entries = self.sessions.get(key).unwrap().conversation().entries();
        let lines = entries.iter().map(|entry| match entry.kind() {
            EntryKind::Message(it) => {
                let who = if it.kind == MessageKind::User {
                    "user: "
                } else {
                    ""
                };
                let text = it.content.iter().map(|it| match it {
                    Content::Text(text) => &**text,
                    _ => "?",
                });
                format!("{who}{}", text.collect::<String>())
            }
            other => format!("{other:?}"),
        });
        lines.collect()
    }

    /// Before which entries it can be forked.
    fn points(&self, key: SessionKey) -> Vec<usize> {
        let entries = self.sessions.get(key).unwrap().conversation().entries();
        let all = 0..entries.len() + 1;
        all.filter(|at| self.sessions.point_before(key, *at).is_some())
            .collect()
    }

    fn point(&self, key: SessionKey, entry: usize) -> ForkPoint {
        self.sessions.point_before(key, entry).expect("it can")
    }

    fn fork(&mut self, point: &ForkPoint) -> SessionKey {
        let forked = self.sessions.fork(point, &folder("agent"), Vec::new());
        forked.expect("it can")
    }

    fn ask(&self, method: &str) -> Value {
        let (sender, answer) = channel();
        let agent = self.sessions.agent();
        agent.request(method, Value::Null, move |result| {
            let _ = sender.send(result);
        });
        answer.recv_timeout(WAIT).unwrap().unwrap()
    }
}

#[test]
fn a_session_is_forked_before_a_message_and_goes_on_by_itself() {
    let (first, key) = opened(&script(), &["--fork=cut"]);
    assert_eq!(first.points(key), [2, 4]);
    let whole = first.lines(key);

    let mut second = started(&script(), &["--fork=cut", "--tools"]);
    let tool = Tool {
        name: "x".into(),
        title: "X".into(),
        description: "x".into(),
        input: json!({"type": "object"}),
        only_reads: true,
    };
    let tools = vec![ToolSet {
        name: "xmide-x".into(),
        tools: vec![tool],
    }];
    let servers = vec![UserServer {
        name: "files".into(),
        reached: Reached::Program {
            command: "/bin/files".into(),
            args: Vec::new(),
            env: Vec::new(),
        },
    }];
    // All that it has is what it is given here, and nothing is of the first.
    let other = folder("other");
    let meta = json!({"one": {"two": ["x"]}});
    let given = Given {
        tools,
        servers,
        meta: meta.clone(),
    };
    let point = first.point(key, 4);
    let copy = second.sessions.fork(&point, &other, given).expect("it can");
    let mut seen = Vec::new();
    while second.sessions.get(copy).unwrap().state() == SessionState::Starting {
        second.receive();
        let session = second.sessions.get(copy).unwrap();
        let is_there = session.state() != SessionState::Starting;
        assert_eq!(session.conversation().entries().is_empty(), !is_there);
        let children = second.sessions.children(copy).count();
        assert_eq!(children, usize::from(is_there));
        let changes = second.sessions.take_changes();
        let entry = |it: &Change| matches!(it, Change::Entry(key, _) if *key == copy);
        assert!(is_there || !changes.iter().any(entry));
        seen = changes.into_iter().filter(entry).collect();
    }
    assert_eq!(
        seen,
        (0..4).map(|at| Change::Entry(copy, at)).collect::<Vec<_>>()
    );
    assert_eq!(
        second.lines(copy),
        ["user: first", "one", "user: second", "two"]
    );
    assert_eq!(second.sessions.get(copy).unwrap().folder(), other);
    // Told of the same twice: the fake agent refuses to open it with others.
    assert_eq!(second.ask("_told"), json!(["fork a", "load a-fork"]));
    let asked = second.ask("_sessions");
    let names: Vec<_> = asked[0]["mcpServers"].as_array().unwrap().iter().collect();
    let names: Vec<_> = names
        .iter()
        .map(|it| it["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        (names, &asked[0]["cwd"]),
        (vec!["xmide-x", "files"], &json!(other))
    );
    assert_eq!(asked[0]["_meta"], meta);
    assert_eq!(second.sessions.get(copy).unwrap().told_servers(), ["files"]);

    second.prompt(copy, "say on");
    second.until_state(copy, SessionState::Idle);
    assert_eq!(second.lines(copy)[4..], ["user: say on", "on"]);
    // It can be forked too, at what the agent gave for it.
    assert_eq!(second.points(copy), [2]);
    let of_copy = second.point(copy, 2);
    let again = second.fork(&of_copy);
    second.until_state(again, SessionState::Idle);
    assert_eq!(second.lines(again), ["user: first", "one"]);
    assert_eq!(second.lines(copy).len(), 6);
    // Nobody told the first of anything.
    assert_eq!(
        (first.lines(key), first.ask("_told")),
        (whole, json!(["load a"]))
    );
}

#[test]
fn one_that_works_or_waits_for_the_user_is_forked_before_what_was_answered() {
    let mut first = started("", &["--fork=cut"]);
    let key = first.sessions.create(&folder("agent"));
    first.until_state(key, SessionState::Idle);
    let prompts = [("m0", "2"), ("m1", "4")].map(|(id, place)| {
        let script = said("agent", id, "yes") + &place_after(place, id);
        first.prompt(key, &script);
        first.until_state(key, SessionState::Idle);
        script
    });
    assert_eq!(first.points(key), [2]);
    let asks = json!({"toolCallId": "t", "title": "t"});
    first.prompt(key, &format!("{}ask {asks}", child()));
    first.until_state(key, SessionState::WaitingForUser);
    // Not before the one that it works on, though it did something for it.
    assert_eq!(first.points(key), [2]);

    // What it keeps of it meanwhile. It does not say the scripts back as they are, but as one line.
    let kept = |script: &str| {
        let text = json!({"type": "text", "text": script});
        update(&json!({"sessionUpdate": "user_message_chunk", "content": text}))
    };
    let [one, two] = &prompts;
    let script = [
        kept(one),
        said("agent", "m0", "yes"),
        kept(two),
        said("agent", "m1", "yes"),
    ];
    let mut second = started(&script.concat(), &["--fork=cut"]);
    let copy = second.fork(&first.point(key, 2));
    second.until_state(copy, SessionState::Idle);
    assert_eq!(second.lines(copy), [format!("user: {one}"), "yes".into()]);

    // Nothing of that answered it, and it goes on.
    let session = first.sessions.get(key).unwrap();
    let id = session.permissions()[0].id;
    assert_eq!(session.state(), SessionState::WaitingForUser);
    assert_eq!(first.sessions.children(key).count(), 1);
    first.sessions.refuse(key, id);
    first.until_state(key, SessionState::Idle);
    // Now that it is answered, before that one too.
    assert_eq!(first.points(key), [2, 4]);
}

#[test]
fn a_fork_that_is_not_right_is_over_with_nothing_in_it() {
    let (first, key) = opened(&script(), &["--fork=cut"]);
    let point = first.point(key, 2);
    let forked = ["fork a", "load a-fork", "close a-fork"];
    for (how, why, told) in [
        ("all", "the agent did not copy the chat up to", &forked[..]),
        ("fail", "the agent refused: no more", &forked),
        ("same", "the agent did not make a copy", &forked[..1]),
        (
            "refuse",
            "the agent refused: Resource not found",
            &forked[..1],
        ),
    ] {
        let mut second = started(&script(), &[&format!("--fork={how}")]);
        let copy = second.fork(&point);
        second.until_state(copy, SessionState::Failed);
        let session = second.sessions.get(copy).unwrap();
        let failure = session.failure().unwrap().to_string();
        assert!(failure.starts_with(why), "{how}: {failure}");
        assert!(session.conversation().entries().is_empty() && !session.is_loading());
        assert_eq!(second.sessions.children(copy).count(), 0);
        assert!(
            !second
                .sessions
                .prompt(copy, vec![Content::Text("x".into())])
        );
        assert_eq!(second.ask("_told"), json!(told), "{how}");
        let changes = second.sessions.take_changes();
        let is_left = |it: &Change| match it {
            Change::Entry(..) => true,
            Change::Session(key) => *key != copy,
            _ => false,
        };
        assert!(!changes.iter().any(is_left), "{how}: {changes:?}");
        assert!(second.sessions.close(copy).is_some());
        assert_eq!(second.sessions.iter().count(), 0);
        assert_eq!(second.ask("_told"), json!(told), "{how}");
    }
    assert_eq!(first.points(key), [2, 4]);
}

#[test]
fn a_whole_session_is_forked_only_while_nothing_goes_on_in_it() {
    // The agent named the place of the end, or not.
    let of_child = said("user", "h0", "do it").replacen("update", "in helper", 1);
    let named = script() + &place_after("9", "m2") + &of_child;
    let less = script() + &place_after("5", "m2");
    let refused = |it: Option<&Failure>| it.map(ToString::to_string);
    for (script, how, why) in [
        (&named, "cut", None),
        (&script(), "all", None),
        (
            &less,
            "cut",
            Some("the agent did not copy all that you said in"),
        ),
    ] {
        let how = format!("--fork={how}");
        let (first, key) = opened(script, &[&how]);
        let point = first.sessions.point_at_end(key).expect("it can");
        assert!(point.is_whole() && !first.point(key, 4).is_whole());
        let mut second = started(script, &[&how]);
        let copy = second.fork(&point);
        second.until(|it| it.get(copy).unwrap().state() != SessionState::Starting);
        let failure = refused(second.sessions.get(copy).unwrap().failure());
        match why {
            None => assert_eq!((second.lines(copy), failure), (first.lines(key), None)),
            Some(why) => {
                assert!(failure.unwrap().starts_with(why));
                assert!(second.lines(copy).is_empty());
            }
        }
        // What a child was told is not the user's.
        let (its, _) = first.sessions.children(key).next().unwrap();
        assert!(first.sessions.point_at_end(its).is_none());
    }
    let (cannot, key) = opened(&script(), &[]);
    assert!(!cannot.sessions.can_fork() && cannot.sessions.point_at_end(key).is_none());

    let (mut first, key) = opened(&script(), &["--fork=all"]);
    first.prompt(
        key,
        "ask {\"toolCallId\": \"t\", \"title\": \"Run it\"}\nsay done",
    );
    assert!(first.sessions.point_at_end(key).is_none());
    first.until_state(key, SessionState::WaitingForUser);
    assert!(first.sessions.point_at_end(key).is_none());
    let id = first.sessions.get(key).unwrap().permissions()[0].id;
    first.sessions.refuse(key, id);
    first.until_state(key, SessionState::Idle);
    assert!(first.sessions.point_at_end(key).is_some());
}

#[test]
fn a_fork_that_is_closed_before_it_is_there_is_closed_at_the_agent() {
    let (first, key) = opened(&script(), &["--fork=cut"]);
    let point = first.point(key, 2);
    for (how, told) in [
        ("cut", &["fork a", "close a-fork"][..]),
        // This is the first one, which may be open elsewhere.
        ("same", &["fork a"]),
    ] {
        let mut second = started(&script(), &[&format!("--fork={how}")]);
        let copy = second.fork(&point);
        assert!(second.sessions.close(copy).is_some());
        // Its answer comes before that of another that is asked for after it.
        let other = second.sessions.create(&folder("agent"));
        second.until_state(other, SessionState::Idle);
        assert_eq!(second.ask("_told"), json!(told));
        assert_eq!(second.sessions.iter().count(), 1);
    }
    // While it is opened.
    let script = script().replacen("update", "hold\nupdate", 1);
    let mut second = started(&script, &["--fork=cut"]);
    let copy = second.fork(&point);
    second.until(|it| it.get(copy).unwrap().is_loading());
    assert!(second.sessions.close(copy).is_some());
    let told = json!(["fork a", "load a-fork", "give up a-fork", "close a-fork"]);
    assert_eq!(second.ask("_told"), told);
}

#[test]
fn there_is_no_point_where_the_agent_cannot_do_it_or_is_another() {
    let (cannot, key) = opened(&script(), &[]);
    assert!(cannot.points(key).is_empty());
    let (resumes, key) = opened(&script(), &["--fork=cut", "--resume"]);
    assert!(resumes.points(key).is_empty());

    let (first, key) = opened(&script(), &["--fork=cut"]);
    let point = first.point(key, 2);
    // A session under it is not one that can be forked.
    let (its, _) = first.sessions.children(key).next().unwrap();
    assert!(first.points(its).is_empty());
    let folder = folder("agent");
    for arguments in [
        &[][..],
        &["--fork=cut", "--resume"],
        &["--fork=cut", "--named=other"],
    ] {
        let mut second = started(&script(), arguments);
        assert_eq!(second.sessions.fork(&point, &folder, Vec::new()), None);
        assert_eq!(second.sessions.iter().count(), 0);
    }
    let mut second = started(&script(), &["--fork=cut"]);
    let near = Path::new("near");
    assert_eq!(second.sessions.fork(&point, near, Vec::new()), None);
}

#[test]
fn an_agent_that_ends_leaves_no_half_of_a_fork_and_the_first_can_still_be_forked() {
    let (mut first, key) = opened(&script(), &["--fork=cut"]);
    first.sessions.agent().close();
    while !matches!(first.receive(), Some(AgentEvent::Exited(_))) {}
    let point = first.point(key, 4);

    let script = format!("{}exit\n{}", said("user", "u0", "first"), script());
    let mut second = started(&script, &["--fork=cut"]);
    let copy = second.fork(&point);
    while !matches!(second.receive(), Some(AgentEvent::Exited(_))) {}
    let session = second.sessions.get(copy).unwrap();
    assert!(matches!(session.failure(), Some(Failure::AgentEnded(_))));
    assert!(session.conversation().entries().is_empty());
}

#[test]
fn a_fork_that_is_refused_says_nothing_of_the_secrets_it_was_given() {
    let (first, key) = opened(&script(), &["--fork=cut"]);
    let mut second = started(&script(), &["--fork=cut", "--quote"]);
    let server = UserServer {
        name: "files".into(),
        reached: Reached::Program {
            command: "/bin/files".into(),
            args: Vec::new(),
            env: vec![("TOKEN".into(), "hush-hush-hush".into())],
        },
    };
    let given = Given {
        tools: Vec::new(),
        servers: vec![server],
        meta: serde_json::Value::Null,
    };
    let point = first.point(key, 2);
    let copy = second.sessions.fork(&point, &folder("agent"), given);
    let copy = copy.expect("it can");
    second.until_state(copy, SessionState::Failed);
    let failure = format!("{:?}", second.sessions.get(copy).unwrap().failure());
    assert!(
        failure.contains("cannot use") && !failure.contains("hush"),
        "{failure}"
    );
}
