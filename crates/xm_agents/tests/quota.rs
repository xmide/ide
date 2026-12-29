//! How much of what the account allows is used, with the fake agent of `../fake_agent/`.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use serde_json::{Value, json};
use xm_agents::{AgentSpec, Change, Content, News, SessionKey, SessionState, Sessions, SignedIn};

const WAIT: Duration = Duration::from_secs(20);

struct Owner {
    sessions: Sessions,
    news: Receiver<News>,
}

fn quota(used: u64) -> Value {
    let meter = json!({"label": "Hush", "usedPercent": used, "window": "PT5H"});
    json!({"pools": [{"label": "Plan", "meters": [meter]}]})
}

fn start(arguments: &[&str]) -> Owner {
    let spec = AgentSpec {
        program: env!("CARGO_BIN_EXE_xm-agents-fake-agent").into(),
        args: arguments.iter().map(ToString::to_string).collect(),
        cwd: std::env::temp_dir(),
        ..AgentSpec::default()
    };
    let (sender, news) = channel();
    let sessions = Sessions::start(&spec, move |news| drop(sender.send(news)));
    let mut owner = Owner {
        sessions: sessions.expect("the fake agent starts"),
        news,
    };
    owner.until(|it| it.agent().details().is_some());
    owner
}

impl Owner {
    fn receive(&mut self, news: News) {
        // It is private: what is printed says nothing of it.
        let printed = format!("{news:?}");
        assert!(
            !printed.contains("Hush") && !printed.contains("2030"),
            "{printed}"
        );
        self.sessions.receive(news);
    }

    fn until(&mut self, done: impl Fn(&Sessions) -> bool) {
        while !done(&self.sessions) {
            let news = self.news.recv_timeout(WAIT).expect("the agent answers");
            self.receive(news);
        }
    }

    /// Has the agent answer this, and takes in all that it said before.
    fn ask(&mut self, method: &str, params: Value) -> Value {
        let (sender, answer) = channel();
        let send = move |it| drop(sender.send(it));
        self.sessions.agent().request(method, params, send);
        let answer = answer.recv_timeout(WAIT).unwrap().unwrap();
        while let Ok(news) = self.news.try_recv() {
            self.receive(news);
        }
        answer
    }

    fn tell(&mut self, method: &str, params: Value) {
        self.ask("_tell", json!({"method": method, "params": params}));
    }

    fn used(&self) -> Option<f64> {
        self.sessions.quota()?.limits[0].used
    }

    fn create(&mut self) -> SessionKey {
        let key = self.sessions.create(&std::env::temp_dir());
        self.until(|it| it.get(key).unwrap().state() == SessionState::Idle);
        key
    }

    fn prompt(&mut self, key: SessionKey, text: &str) {
        let content = vec![Content::Text(text.into())];
        assert!(self.sessions.prompt(key, content));
        self.until(|it| it.get(key).unwrap().last_answer().is_some());
    }
}

#[test]
fn an_agent_that_knows_it_is_asked_and_tells_its_changes() {
    let mut owner = start(&[&format!("--quota={}", quota(10))]);
    owner.until(|it| it.quota().is_some());
    assert_eq!(owner.used(), Some(10.0));
    assert!(owner.sessions.take_changes().contains(&Change::Quota));
    let said_at = owner.sessions.quota().unwrap().said_at;
    owner.tell("quota/status_update", quota(10));
    // The same again is nothing to draw, but it is so now.
    assert!(!owner.sessions.take_changes().contains(&Change::Quota));
    assert!(owner.sessions.quota().unwrap().said_at > said_at);
    owner.tell("quota/status_update", quota(20));
    assert_eq!(owner.used(), Some(20.0));
    assert!(owner.sessions.take_changes().contains(&Change::Quota));
    // Asked for by who looks at it.
    owner.sessions.ask_quota();
    owner.until(|it| it.quota().unwrap().limits[0].used == Some(10.0));
    // What is all of it takes the place of all that was.
    owner.tell("quota/status_update", json!({"pools": []}));
    assert!(owner.sessions.quota().is_none());
}

/// Who hears each thing by itself writes the prompt again when it hears of the refusal.
#[test]
fn a_prompt_is_answered_once_it_is_known_to_be_refused_for_it() {
    let mut owner = start(&[]);
    let key = owner.create();
    let content = vec![Content::Text("say hello\nexceed null".into())];
    assert!(owner.sessions.prompt(key, content));
    loop {
        let news = owner.news.recv_timeout(WAIT).expect("the agent answers");
        owner.receive(news);
        let is_answered = owner.sessions.get(key).unwrap().last_answer().is_some();
        assert_eq!(owner.sessions.take_quota_refused(), is_answered);
        if is_answered {
            break;
        }
    }
}

#[test]
fn one_that_does_not_know_or_does_not_answer_is_no_error() {
    // Only what was sent to know the number.
    let last_request = |owner: &mut Owner| {
        let call = owner.sessions.agent().request("_echo", Value::Null, |_| {});
        format!("{call:?}")
    };
    let mut without = start(&[]);
    without.ask("_echo", Value::Null);
    let before = last_request(&mut without);
    without.sessions.ask_quota();
    let after = last_request(&mut without);
    let number = |it: &str| -> u64 {
        let digits: String = it.chars().filter(char::is_ascii_digit).collect();
        digits.parse().unwrap()
    };
    assert_eq!(number(&after), number(&before) + 1);

    for how in ["--quota=refuse", "--quota=never"] {
        let mut owner = start(&[how]);
        let key = owner.create();
        owner.prompt(key, "say hello");
        assert!(owner.sessions.quota().is_none(), "{how}");
        assert!(owner.sessions.get(key).unwrap().failure().is_none());
        // One that never answers is not asked again and again.
        owner.sessions.ask_quota();
        let before = number(&last_request(&mut owner));
        owner.sessions.ask_quota();
        assert_eq!(number(&last_request(&mut owner)), before + 1);
        // What it tells by itself counts.
        owner.tell("quota/status_update", quota(5));
        assert_eq!(owner.used(), Some(5.0));
    }
}

#[test]
fn it_is_gone_with_the_account_and_with_the_agent() {
    let account = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("account-quota");
    std::fs::write(&account, "").unwrap();
    let account = format!("--account={}", account.display());
    // It is not answered: what is there is only what was told.
    let mut owner = start(&[&account, "--quota=never", "--auth-status"]);
    let key = owner.create();
    let told = |owner: &mut Owner| {
        owner.tell("quota/status_update", quota(50));
        assert!(owner.used().is_some());
        owner.sessions.take_changes();
    };
    told(&mut owner);
    // Another account, maybe.
    owner.tell("auth/status_update", json!({"state": "authenticated"}));
    assert!(owner.used().is_none());
    assert!(owner.sessions.take_changes().contains(&Change::Quota));
    // That the user is signed in is asked for, and is no news.
    told(&mut owner);
    owner.sessions.ask_auth_status();
    owner.ask("_echo", Value::Null);
    assert_eq!(owner.sessions.auth().said(), SignedIn::Yes);
    assert!(owner.used().is_some());
    assert!(owner.sessions.sign_out());
    owner.until(|it| it.auth().work().is_none());
    assert!(owner.used().is_none());
    // As another one, by the way of the agent.
    told(&mut owner);
    assert!(owner.sessions.sign_in("browser"));
    owner.until(|it| it.auth().work().is_none());
    assert!(owner.used().is_none());
    assert!(owner.sessions.sign_out());
    owner.until(|it| it.auth().work().is_none());
    // A prompt is refused, as the user is signed out elsewhere.
    owner.tell("auth/status_update", json!({"state": "authenticated"}));
    told(&mut owner);
    owner.prompt(key, "say hello");
    assert_eq!(owner.sessions.auth().said(), SignedIn::No);
    assert!(owner.used().is_none());
    // Told while they are out, as with a key of their own, it stays.
    told(&mut owner);
    owner.ask("_echo", Value::Null);
    assert!(owner.used().is_some());

    let mut owner = start(&["--quota=never"]);
    let key = owner.create();
    told(&mut owner);
    let content = vec![Content::Text("exit".into())];
    assert!(owner.sessions.prompt(key, content));
    owner.until(|it| it.get(key).unwrap().state() == SessionState::Failed);
    owner.until(|it| it.quota().is_none());
}

#[test]
fn an_answer_for_the_account_before_is_not_of_this_one() {
    let mut owner = start(&[&format!("--quota={}", quota(10))]);
    owner.until(|it| it.quota().is_some());
    owner.sessions.ask_quota();
    let late = owner.news.recv_timeout(WAIT).unwrap();
    owner.tell("auth/status_update", json!({"state": "authenticated"}));
    // That one is asked for too, and is told something else since.
    owner.until(|it| it.quota().is_some());
    owner.tell("quota/status_update", quota(90));
    owner.receive(late);
    assert_eq!(owner.used(), Some(90.0));
}

#[test]
fn a_prompt_that_it_refuses_says_when_it_can_go_on() {
    let mut owner = start(&["--quota=never"]);
    let key = owner.create();
    owner.prompt(
        key,
        "exceed {\"resetsAt\": \"2030-01-02T03:04:05Z\", \"poolId\": \"Hush\"}",
    );
    let at = owner.sessions.goes_on(key).unwrap();
    assert_eq!(at.to_string(), "2030-01-02T03:04:05Z");
    assert!(owner.sessions.take_quota_refused());
    assert!(!owner.sessions.take_quota_refused());
    // It does not say it the next time.
    owner.prompt(key, "exceed null");
    assert!(owner.sessions.goes_on(key).is_none() && owner.sessions.take_quota_refused());
    owner.prompt(key, "fail other");
    assert!(!owner.sessions.take_quota_refused());
}

#[test]
fn two_chats_of_one_account_have_each_what_their_own_agent_said() {
    let mut one = start(&["--quota=never"]);
    let mut other = start(&["--quota=never"]);
    one.tell("quota/status_update", quota(50));
    other.ask("_echo", Value::Null);
    assert!(other.used().is_none());
    other.tell("quota/status_update", quota(60));
    assert_eq!((one.used(), other.used()), (Some(50.0), Some(60.0)));
    // The end of one says nothing of the account to the other.
    one.sessions.agent().end();
    one.until(|it| it.quota().is_none());
    other.ask("_echo", Value::Null);
    assert_eq!(other.used(), Some(60.0));
}
