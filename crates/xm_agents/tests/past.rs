//! The sessions that an agent keeps from before, with the fake agent of `../fake_agent/`.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use serde_json::{Value, json};
use xm_agents::{
    AgentEvent, AgentSpec, Change, Content, Failure, News, PastAbilities, PastSession, PastWork,
    SessionState, Sessions,
};

const WAIT: Duration = Duration::from_secs(20);

/// Who owns the sessions, as a view does.
struct Owner {
    sessions: Sessions,
    news: Receiver<News>,
    folder: PathBuf,
}

/// A session of before, of the folder of the test unless it says another.
fn kept(id: &str, title: &str) -> Value {
    json!({"sessionId": id, "title": title, "updatedAt": "2026-12-27T10:00:00Z"})
}

/// The fake agent, ready, that keeps these. The folder is of one test only.
fn start(name: &str, mut kept: Value, arguments: &[&str]) -> Owner {
    let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("past-{name}"));
    std::fs::create_dir_all(&folder).unwrap();
    let folder = folder.canonicalize().unwrap();
    for it in kept.as_array_mut().unwrap() {
        if it["cwd"].is_null() {
            it["cwd"] = json!(folder);
        }
    }
    let mut args = vec![format!("--kept={kept}")];
    args.extend(arguments.iter().map(ToString::to_string));
    let spec = AgentSpec {
        program: env!("CARGO_BIN_EXE_xm-agents-fake-agent").into(),
        args,
        cwd: folder.clone(),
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
        folder,
    };
    while !matches!(owner.receive(), Some(AgentEvent::Ready)) {}
    owner
}

/// The same, with the list of them.
fn listed(name: &str, kept: Value, arguments: &[&str]) -> Owner {
    let mut owner = start(name, kept, arguments);
    assert!(owner.sessions.list_past(&owner.folder.clone()));
    owner.until(|it| !it.past().is_asking());
    owner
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

    fn past(&self, at: usize) -> PastSession {
        self.sessions.past().found()[at].clone()
    }

    fn titles(&self) -> Vec<&str> {
        let found = self.sessions.past().found().iter();
        found.map(|it| it.title().unwrap_or("-")).collect()
    }

    fn work(&self, past: &PastSession) -> Option<&PastWork> {
        self.sessions.past().work(past)
    }
}

#[test]
fn what_an_agent_can_do_with_the_sessions_it_keeps_is_known_before() {
    let all = PastAbilities {
        list: true,
        load: true,
        resume: false,
        delete: true,
        rename: true,
    };
    let owner = start("can", json!([]), &[]);
    assert_eq!(owner.sessions.past_abilities(), Some(all));

    // One that cannot is not asked.
    let mut owner = listed("can", json!([kept("a", "A")]), &["--no-past"]);
    let past = owner.past(0);
    let abilities = owner.sessions.past_abilities().unwrap();
    assert!(!abilities.delete && !abilities.load && !abilities.rename);
    assert!(!owner.sessions.delete_past(&past));
    assert_eq!(owner.work(&past), None);
}

#[test]
fn the_sessions_of_a_folder_are_listed_in_parts() {
    let mut elsewhere = kept("x", "X");
    elsewhere["cwd"] = "/another".into();
    let mut untitled = kept("c", "");
    untitled["updatedAt"] = "yesterday".into();
    let all = json!([
        kept("a", "A"),
        elsewhere,
        kept("b", "B"),
        // Its id is not a name.
        kept("raw-id", "raw-id"),
        untitled,
        kept("a", "again"),
    ]);
    let arguments = ["--page=2", "--list=everywhere"];
    let mut owner = listed("parts", all, &arguments);
    assert_eq!(owner.titles(), ["A"]);
    assert_eq!(owner.sessions.past().elsewhere(), 1);
    assert!(owner.sessions.take_changes().contains(&Change::Past));

    assert!(owner.sessions.list_more_past());
    assert_eq!(owner.sessions.take_changes(), [Change::Past].into());
    assert!(!owner.sessions.list_more_past(), "one part at a time");
    owner.until(|it| !it.past().is_asking());
    assert_eq!(owner.sessions.take_changes(), [Change::Past].into());
    assert_eq!(owner.titles(), ["A", "B", "-"]);
    assert!(owner.sessions.list_more_past());
    owner.until(|it| !it.past().is_asking());
    assert_eq!(owner.titles(), ["A", "B", "-", "-"]);
    let past = owner.sessions.past();
    assert!(!past.has_more() && !past.leaves_out());
    assert_eq!(past.folder(), Some(&*owner.folder));
    let updated = past.found()[0].updated().unwrap();
    assert_eq!(updated.to_string(), "2026-12-27T10:00:00Z");
    assert_eq!(past.found()[3].updated(), None);
    assert!(!owner.sessions.list_more_past());
    assert!(!owner.sessions.list_past("not/a/place".as_ref()));
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let not_text = std::ffi::OsStr::from_bytes(b"/\xff");
        assert!(!owner.sessions.list_past(not_text.as_ref()));
    }

    // From the start again.
    assert!(owner.sessions.list_past(&owner.folder.clone()));
    assert!(owner.titles().is_empty());

    // None is asked for when the agent is gone.
    owner.until(|it| it.past().has_more());
    owner.sessions.agent().close();
    while !matches!(owner.receive(), Some(AgentEvent::Exited(_))) {}
    assert!(!owner.sessions.list_more_past());
}

#[test]
fn a_list_that_does_not_come_says_so_or_is_not_waited_for() {
    let all = || json!([kept("a", "A")]);
    let mut owner = listed("lists", all(), &["--list=refuse"]);
    let failure = owner.sessions.past().failure();
    assert!(matches!(failure, Some(Failure::Refused(error)) if error.code == -32000));
    assert_eq!(owner.sessions.auth().refusals(), 1);
    assert!(owner.sessions.take_changes().contains(&Change::Auth));
    let owner = listed("lists", all(), &["--list=wrong"]);
    let failure = owner.sessions.past().failure();
    assert!(matches!(failure, Some(Failure::Broken(_))));

    let mut owner = start("lists", all(), &["--list=never"]);
    let folder = owner.folder.clone();
    assert!(owner.sessions.list_past(&folder));
    owner.sessions.take_changes();
    owner.sessions.stop_listing();
    assert!(!owner.sessions.past().is_asking());
    assert_eq!(owner.sessions.take_changes(), [Change::Past].into());
    // The agent was told, and says so. Nobody waits for that.
    owner.receive();
    assert!(owner.sessions.past().failure().is_none() && owner.sessions.take_changes().is_empty());
    assert!(owner.sessions.list_past(&folder));
    owner.sessions.agent().close();
    while !matches!(owner.receive(), Some(AgentEvent::Exited(_))) {}
    let past = owner.sessions.past();
    assert!(!past.is_asking() && past.failure().is_some());
    assert!(!owner.sessions.list_past(&folder));

    // The first answer comes when the second is waited for, and is of nobody.
    let mut owner = start("lists", all(), &["--list=hold"]);
    let folder = owner.folder.clone();
    assert!(owner.sessions.list_past(&folder.join("other")));
    assert!(owner.sessions.list_past(&folder));
    owner.receive();
    assert!(owner.sessions.past().is_asking());
    owner.until(|it| !it.past().is_asking());
    assert_eq!(owner.titles(), ["A"]);
    assert_eq!(owner.sessions.past().elsewhere(), 0);
}

#[test]
fn a_session_is_deleted_as_the_agent_says_and_not_one_that_is_open() {
    let all = json!([kept("fake-1", "A"), kept("b", "B"), kept("c", "C")]);
    let mut owner = listed("deletes", all.clone(), &[]);
    let (a, b) = (owner.past(0), owner.past(1));
    assert!(a.is(&a.clone()) && !a.is(&b));
    // One that is made now has the name of the first.
    let key = owner.sessions.create(&owner.folder.clone());
    assert_eq!(owner.sessions.opened(&a), None);
    owner.until(|it| it.get(key).unwrap().state() == SessionState::Idle);
    assert_eq!(owner.sessions.opened(&a), Some(key));
    assert!(!owner.sessions.delete_past(&a));

    owner.sessions.take_changes();
    assert!(owner.sessions.delete_past(&b));
    assert_eq!(owner.work(&b), Some(&PastWork::Deleting));
    assert_eq!(owner.sessions.take_changes(), [Change::Past].into());
    assert!(!owner.sessions.delete_past(&b), "it was asked");
    // It is known also in a new list.
    assert!(owner.sessions.list_past(&owner.folder.clone()));
    assert_eq!(owner.work(&b), Some(&PastWork::Deleting));
    owner.until(|it| it.past().work(&b).is_none() && !it.past().is_asking());
    assert_eq!(owner.titles(), ["A", "C"]);
    // One that is not there any more is as good as deleted.
    assert!(owner.sessions.delete_past(&b));
    owner.until(|it| it.past().work(&b).is_none());
    assert!(owner.sessions.close(key).is_some());
    let changes = owner.sessions.take_changes();
    assert!(changes.contains(&Change::Past), "closing another keeps it");
    assert!(owner.sessions.delete_past(&a));
    owner.until(|it| it.past().work(&a).is_none());
    assert_eq!(owner.titles(), ["C"]);

    let mut owner = listed("deletes", all, &["--keeps"]);
    let a = owner.past(0);
    assert!(owner.sessions.delete_past(&a));
    owner.until(|it| it.past().work(&a) != Some(&PastWork::Deleting));
    let Some(PastWork::NotDeleted(Failure::Refused(error))) = owner.work(&a) else {
        panic!("it was refused");
    };
    assert_eq!(error.message, "it is kept");
    assert_eq!(owner.titles(), ["A", "B", "C"]);
    // It can be tried again, and what failed is forgotten with the list.
    assert!(owner.sessions.delete_past(&a));
    owner.until(|it| it.past().work(&a) != Some(&PastWork::Deleting));
    assert!(owner.sessions.list_past(&owner.folder.clone()));
    assert_eq!(owner.work(&a), None);
}

#[test]
fn a_subagent_of_an_open_session_is_not_deleted() {
    let mut owner = listed("subagents", json!([kept("s0", "A"), kept("b", "B")]), &[]);
    let key = owner.sessions.create(&owner.folder.clone());
    owner.until(|it| it.get(key).unwrap().state() == SessionState::Idle);
    let mut run = |numbers: std::ops::Range<usize>| {
        let said = numbers.map(|it| {
            let said = json!({"sessionUpdate": "subagent_update", "sessionId": format!("s{it}"),
                "state": {"state": "idle"}});
            format!("in fake-1 {said}\n")
        });
        let script = Content::Text(said.collect());
        assert!(owner.sessions.prompt(key, vec![script]));
        owner.until(|it| it.get(key).unwrap().state() == SessionState::Idle);
    };
    run(0..1);
    run(1..1001);
    let (a, b) = (owner.past(0), owner.past(1));
    assert_eq!(owner.sessions.get(key).unwrap().children_let_go(), 1);
    assert_eq!(owner.sessions.opened(&a), None);
    assert!(!owner.sessions.delete_past(&a) && owner.sessions.delete_past(&b));
    owner.sessions.close(key);
    assert!(owner.sessions.delete_past(&a));
}

#[test]
fn a_list_is_asked_for_again_beside_what_is_there() {
    let file = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("past-anew.json");
    let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("past-anew");
    std::fs::create_dir_all(&folder).unwrap();
    let folder = folder.canonicalize().unwrap();
    let write = |what: Value| {
        let new = file.with_extension("new");
        std::fs::write(&new, what.to_string()).unwrap();
        std::fs::rename(new, &file).unwrap();
    };
    let are = |ids: &[&str]| {
        let one = |id: &&str| json!({"sessionId": id, "title": id.to_uppercase(), "cwd": folder});
        write(ids.iter().map(one).collect());
    };
    are(&["a", "b", "c", "d"]);
    let its = format!("--kept-file={}", file.display());
    let arguments = [&*its, "--kept-again", "--page=1", "--change=never"];
    let mut owner = start("anew", json!([]), &arguments);
    assert!(!owner.sessions.list_past_again(), "there is none yet");
    let is_done = |it: &Sessions| !it.past().is_asking() && !it.past().is_looking_again();
    assert!(owner.sessions.list_past(&folder));
    assert!(!owner.sessions.list_past_again(), "one at a time");
    owner.until(is_done);
    assert!(owner.sessions.list_more_past());
    owner.until(is_done);
    assert_eq!(owner.titles(), ["A", "B"]);

    // As far as before, in as many parts as that takes.
    std::fs::remove_file(&file).unwrap();
    let b = owner.past(1);
    assert!(owner.sessions.rename_past(&b, "Other"));
    assert!(owner.sessions.list_past_again());
    assert!(!owner.sessions.list_past_again() && !owner.sessions.list_more_past());
    assert!(!owner.sessions.past().is_asking() && owner.sessions.past().is_looking_again());
    assert_eq!(owner.titles(), ["A", "B"]);
    are(&["new", "a", "b", "c"]);
    owner.until(is_done);
    // None goes away for a new one.
    assert_eq!(owner.titles(), ["NEW", "A", "B"]);
    assert_eq!(owner.work(&b), Some(&PastWork::Renaming));
    assert!(owner.sessions.past().has_more());

    // One that is gone is not looked for without an end.
    are(&["new", "a", "p", "q", "r", "s", "t"]);
    assert!(owner.sessions.list_past_again());
    owner.until(is_done);
    assert_eq!(owner.titles(), ["NEW", "A", "P", "Q", "R", "S"]);
    assert!(owner.sessions.past().has_more());

    // What does not come takes nothing away, and is tried again as that.
    write(json!("none"));
    assert!(owner.sessions.list_past_again());
    owner.until(is_done);
    assert!(owner.sessions.past().failure().is_some());
    assert_eq!(owner.titles(), ["NEW", "A", "P", "Q", "R", "S"]);
    are(&["x"]);
    assert!(owner.sessions.list_more_past());
    owner.until(is_done);
    let past = owner.sessions.past();
    assert!(past.failure().is_none() && !past.has_more());
    assert_eq!(owner.titles(), ["X"]);

    // Also where there was no more to ask for.
    write(json!("none"));
    assert!(owner.sessions.list_past_again());
    owner.until(is_done);
    are(&["x"]);
    assert!(owner.sessions.list_more_past());
    assert_eq!(owner.titles(), ["X"]);
    owner.until(is_done);

    // Nobody waits for it any more: it is as it was.
    std::fs::remove_file(&file).unwrap();
    assert!(owner.sessions.list_past_again());
    owner.sessions.stop_listing();
    assert!(is_done(&owner.sessions));
    assert_eq!(owner.titles(), ["X"]);
}
