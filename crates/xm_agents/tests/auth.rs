//! Signing in to an agent, with the fake agent of `../fake_agent/`.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use serde_json::{Value, json};
use xm_agents::{
    AUTH_REQUIRED, AgentEvent, AgentSpec, AuthWork, Change, Content, ElicitationAnswer, Failure,
    News, SessionKey, SessionState, Sessions, SignedIn, Wanted, Written,
};

const WAIT: Duration = Duration::from_secs(20);

struct Owner {
    sessions: Sessions,
    news: Receiver<News>,
}

/// An account that is not there yet, for the test called `name`.
fn account(name: &str) -> PathBuf {
    let account = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("account-{name}"));
    let _ = std::fs::remove_file(&account);
    account
}

fn start(account: &Path, arguments: &[&str]) -> Owner {
    let account = format!("--account={}", account.display());
    let arguments = [&[&*account], arguments].concat();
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
    fn until(&mut self, done: impl Fn(&Sessions) -> bool) {
        while !done(&self.sessions) {
            let news = self.news.recv_timeout(WAIT).expect("the agent answers");
            assert!(!format!("{news:?}").contains("a@b.c"));
            self.sessions.receive(news);
        }
    }

    /// Has the agent answer this, and takes in all that it said before.
    fn ask(&mut self, method: &str, params: Value) {
        let (sender, answer) = channel();
        let send = move |it| drop(sender.send(it));
        self.sessions.agent().request(method, params, send);
        answer.recv_timeout(WAIT).unwrap().unwrap();
        while let Ok(news) = self.news.try_recv() {
            // Who the user is stays with the agent.
            assert!(!format!("{news:?}").contains("a@b.c"));
            self.sessions.receive(news);
        }
    }

    /// A session, once it is made or refused.
    fn create(&mut self) -> SessionKey {
        let key = self.sessions.create(&std::env::temp_dir());
        self.until(|it| it.get(key).unwrap().state() != SessionState::Starting);
        key
    }

    fn prompt(&mut self, key: SessionKey) {
        assert!(self.sessions.prompt(key, vec![Content::Text("hi".into())]));
        self.until(|it| it.get(key).unwrap().last_answer().is_some());
    }

    fn sign_in(&mut self) {
        assert!(self.sessions.sign_in("browser"));
    }

    fn asked(&self) -> usize {
        self.sessions.asked_outside().len()
    }
}

#[test]
fn a_refused_user_is_signed_in_by_the_way_of_the_agent() {
    let account = account("refused");
    let mut owner = start(&account, &[]);
    assert_eq!(owner.sessions.auth().said(), SignedIn::Unknown);
    let refused = owner.create();
    let failure = owner.sessions.get(refused).unwrap().failure();
    let is_for_it = |it: &Failure| matches!(it, Failure::Refused(it) if it.code == AUTH_REQUIRED);
    assert!(failure.is_some_and(is_for_it), "{failure:?}");
    assert_eq!(owner.sessions.auth().said(), SignedIn::No);
    assert!(owner.sessions.take_changes().contains(&Change::Auth));

    // Not by one that is a program for a terminal, or that it did not name.
    assert!(!owner.sessions.sign_in("shell") && !owner.sessions.sign_in("other"));
    owner.sign_in();
    // One at a time.
    assert!(!owner.sessions.sign_in("browser"));
    owner.until(|it| !it.auth().work().is_some());
    assert!(account.exists());
    assert_eq!(owner.sessions.auth().said(), SignedIn::Yes);
    assert_eq!(owner.sessions.take_auth_done(), Some(AuthWork::SigningIn));
    assert_eq!(owner.sessions.take_auth_done(), None);
    // On the same connection.
    let key = owner.create();
    assert_eq!(owner.sessions.get(key).unwrap().state(), SessionState::Idle);
}

#[test]
fn a_prompt_can_be_what_is_refused_and_a_failure_changes_nothing() {
    let mut owner = start(
        &account("late"),
        &["--late-refusal", "--authenticate=refuse"],
    );
    let key = owner.create();
    // That there is a session says nothing.
    assert_eq!(owner.sessions.auth().said(), SignedIn::Unknown);
    owner.prompt(key);
    assert_eq!(owner.sessions.auth().said(), SignedIn::No);
    owner.sign_in();
    owner.until(|it| !it.auth().work().is_some());
    let auth = owner.sessions.auth();
    assert_eq!(auth.said(), SignedIn::No);
    assert_eq!(auth.failure().unwrap().1.message, "no\u{202e} browser");
    assert_eq!(owner.sessions.take_auth_done(), None);

    // Signed in elsewhere: an answer takes the no back, and is no yes.
    let elsewhere = account("elsewhere");
    let mut owner = start(&elsewhere, &["--late-refusal"]);
    let key = owner.create();
    owner.prompt(key);
    std::fs::write(&elsewhere, "").unwrap();
    owner.prompt(key);
    assert_eq!(owner.sessions.auth().said(), SignedIn::Unknown);
}

#[test]
fn what_is_asked_while_signing_in_is_answered_and_goes_with_it() {
    let mut owner = start(&account("asks"), &["--authenticate=ask"]);
    use ElicitationAnswer::{Accept, Decline};
    for (answer, said) in [(Decline, SignedIn::Unknown), (Accept, SignedIn::Yes)] {
        owner.sign_in();
        owner.until(|it| it.asked_outside().len() == 1);
        assert!(owner.sessions.take_changes().contains(&Change::Auth));
        let asked = owner.sessions.asked_outside().next().unwrap();
        assert!(
            matches!(&asked.wanted, Wanted::Page { url, .. } if url == "https://example.com/in")
        );
        let id = asked.id;
        assert!(owner.sessions.answer_elicitation(None, id, answer));
        assert!(!owner.sessions.answer_elicitation(None, id, answer));
        owner.until(|it| !it.auth().work().is_some());
        assert_eq!(owner.sessions.auth().said(), said);
    }
    // It is not wanted once the agent went on without it, or says that it is finished.
    owner.sign_in();
    owner.until(|it| it.asked_outside().len() == 1);
    owner.ask("_go_on", Value::Null);
    assert_eq!(
        (owner.asked(), owner.sessions.auth().work().is_some()),
        (0, false)
    );
    owner.sign_in();
    owner.until(|it| it.asked_outside().len() == 1);
    let finished = json!({"elicitationId": "in"});
    let finished = json!({"method": "elicitation/complete", "params": finished});
    owner.sessions.agent().request("_tell", finished, |_| {});
    owner.until(|it| it.asked_outside().len() == 0 && !it.auth().work().is_some());
    // Its question was answered as cancelled.
    let failure = owner.sessions.auth().failure().unwrap();
    assert_eq!(failure.1.message, "not opened");

    // No more than there is room for, and none when the agent has ended.
    owner.sign_in();
    owner.until(|it| it.asked_outside().len() == 1);
    let id = owner.last_request();
    let long = "x".repeat(600 * 1024);
    let page = |message: &str| {
        json!({"method": "elicitation/create", "params": {"mode": "url", "url": "https://a.b",
            "elicitationId": "more", "message": message, "requestId": id}})
    };
    for (message, count) in [(&*long, 2), (&long, 2), ("short", 3)] {
        owner.ask("_ask", page(message));
        assert_eq!(owner.asked(), count);
    }
    // Nor for a request that does not wait: there was none like that.
    let mut of_none = page("short");
    of_none["params"]["requestId"] = json!(99999);
    owner.ask("_ask", of_none);
    assert_eq!(owner.asked(), 3);
    owner.sessions.agent().end();
    while !matches!(
        owner
            .sessions
            .receive(owner.news.recv_timeout(WAIT).unwrap()),
        Some(AgentEvent::Exited(_))
    ) {}
    assert_eq!(
        (owner.asked(), owner.sessions.auth().work().is_some()),
        (0, false)
    );
    assert!(owner.sessions.auth().failure().is_none());
    assert!(!owner.sessions.sign_in("browser"));
}

impl Owner {
    /// The number of the request that was sent last.
    fn last_request(&self) -> u64 {
        // They are given in order.
        let call = self.sessions.agent().request("_echo", Value::Null, |_| {});
        let next: u64 = format!("{call:?}")
            .trim_matches(|it: char| !it.is_ascii_digit())
            .parse()
            .unwrap();
        next - 1
    }
}

#[test]
fn signing_in_is_stopped_also_when_the_agent_does_not_hear() {
    // It hears.
    let mut owner = start(&account("stopped"), &["--authenticate=ask"]);
    owner.sign_in();
    owner.until(|it| it.asked_outside().len() == 1);
    owner.sessions.stop_auth();
    assert_eq!(
        (owner.asked(), owner.sessions.auth().work().is_some()),
        (0, false)
    );
    owner.ask("_echo", Value::Null);
    let auth = owner.sessions.auth();
    assert!(auth.failure().is_none() && auth.said() == SignedIn::Unknown);
    // A try that comes to nothing says nothing.
    assert_eq!(owner.sessions.take_auth_said(), None);

    // It does not, and asks for the one that was stopped while there is another.
    let mut owner = start(&account("deaf"), &["--authenticate=deaf"]);
    owner.sign_in();
    let stopped = owner.last_request();
    owner.sessions.stop_auth();
    owner.sign_in();
    let ask = |of: u64| {
        json!({"method": "elicitation/create", "params": {"mode": "url", "message": "Go",
            "url": "https://a.b", "elicitationId": "late", "requestId": of}})
    };
    owner.ask("_ask", ask(stopped));
    assert_eq!(
        (owner.asked(), owner.sessions.auth().work().is_some()),
        (0, true)
    );
    // What is asked for another request stays, until the agent is left.
    owner.sessions.agent().request("_wait", Value::Null, |_| {});
    let other = owner.last_request();
    owner.ask("_ask", ask(other));
    owner.sessions.stop_auth();
    assert_eq!(
        (owner.asked(), owner.sessions.auth().work().is_some()),
        (1, false)
    );
    owner.sessions.leave_outside();
    assert_eq!(owner.asked(), 0);
    // What it did all the same is so.
    owner.ask("_go_on", Value::Null);
    assert_eq!(owner.sessions.auth().said(), SignedIn::Yes);
    assert_eq!(owner.sessions.take_auth_done(), Some(AuthWork::SigningIn));
}

#[test]
fn a_form_asked_while_signing_in_is_filled_in_without_a_session() {
    let account = account("form");
    let mut owner = start(&account, &["--authenticate=form"]);
    let asked = |owner: &mut Owner| {
        owner.sign_in();
        owner.until(|it| it.asked_outside().len() == 1);
        let asked = owner.sessions.asked_outside().next().unwrap();
        let Wanted::Form(form) = &asked.wanted else {
            panic!("no form: {asked:?}");
        };
        (asked.id, form.clone())
    };
    // One that nobody filled in is not accepted, whoever says so.
    let (id, _) = asked(&mut owner);
    let accept = ElicitationAnswer::Accept;
    assert!(owner.sessions.answer_elicitation(None, id, accept));
    owner.until(|it| it.auth().work().is_none());
    assert!(owner.sessions.auth().failure().is_some() && !account.exists());

    let (id, form) = asked(&mut owner);
    let filled = |text: &str| form.fill(&[Written::Text(text.into())]).unwrap();
    assert!(owner.sessions.fill(None, id, filled("red")));
    assert!(!owner.sessions.fill(None, id, filled("red")));
    owner.until(|it| it.auth().work().is_none());
    assert_eq!(owner.sessions.auth().said(), SignedIn::Yes);
    assert!(account.exists());
    // With a session too: it is of none all the same.
    let key = owner.create();
    let (id, _) = asked(&mut owner);
    assert!(owner.sessions.fill(key, id, filled("red")));
    owner.until(|it| it.auth().work().is_none());
    assert!(owner.sessions.auth().failure().is_none());

    let (id, _) = asked(&mut owner);
    owner.sessions.stop_auth();
    assert_eq!(owner.asked(), 0);
    assert!(!owner.sessions.fill(None, id, filled("red")));
}

#[test]
fn the_user_is_signed_out_by_an_agent_that_can() {
    let account = account("out");
    std::fs::write(&account, "").unwrap();
    let mut owner = start(&account, &[]);
    assert!(owner.sessions.sign_out());
    assert_eq!(owner.sessions.auth().work(), Some(AuthWork::SigningOut));
    assert!(!owner.sessions.sign_in("browser") && !owner.sessions.sign_out());
    owner.until(|it| it.auth().work().is_none());
    assert_eq!(owner.sessions.auth().said(), SignedIn::No);
    assert!(!account.exists());
    assert_eq!(owner.sessions.take_auth_done(), Some(AuthWork::SigningOut));
    assert_eq!(owner.sessions.take_auth_said(), Some(SignedIn::No));

    let mut owner = start(&account, &["--keep-in"]);
    assert!(owner.sessions.sign_out());
    owner.until(|it| it.auth().work().is_none());
    let auth = owner.sessions.auth();
    assert_eq!(auth.said(), SignedIn::Unknown);
    assert_eq!(auth.failure().unwrap().0, AuthWork::SigningOut);
}

#[test]
fn an_agent_that_knows_is_asked_and_says_when_it_changes() {
    let mut owner = start(&account("status"), &["--auth-status"]);
    // Not before somebody wants to know.
    owner.ask("_echo", Value::Null);
    assert_eq!(owner.sessions.auth().said(), SignedIn::Unknown);
    owner.sessions.ask_auth_status();
    owner.until(|it| it.auth().said() == SignedIn::No);
    for (state, said) in [
        ("authenticated", SignedIn::Yes),
        ("not_required", SignedIn::NotNeeded),
        ("_theirs", SignedIn::Unknown),
        ("unauthenticated", SignedIn::No),
    ] {
        let params = json!({"method": "auth/status_update",
            "params": {"state": state, "accounts": [{"label": "Pro", "email": "a@b.c"}]}});
        owner.ask("_tell", params);
        assert_eq!(owner.sessions.auth().said(), said);
        assert_eq!(owner.sessions.take_auth_said(), Some(said));
    }
}

#[test]
fn who_the_user_is_is_known_while_the_agent_runs_and_says_it() {
    let mut owner = start(&account("who"), &["--auth-status"]);
    let known = |owner: &Owner| {
        let accounts = owner.sessions.auth().accounts()?;
        let email = |it: &xm_agents::Account| it.email.clone();
        Some(accounts.all().iter().filter_map(email).collect::<Vec<_>>())
    };
    let tell = |owner: &mut Owner, method: &str, state: &str, email: &str| {
        let accounts = json!([{"label": "Pro", "email": email}]);
        let params = json!({"state": state, "accounts": accounts});
        owner.ask("_tell", json!({"method": method, "params": params}));
    };
    let update = "auth/status_update";
    tell(&mut owner, update, "authenticated", "a@b.c");
    assert_eq!(known(&owner).unwrap(), ["a@b.c"]);
    // Whoever shows it does not lose it if the agent only says the same again.
    let held = Arc::downgrade(owner.sessions.auth().accounts().unwrap());
    tell(&mut owner, update, "authenticated", "a@b.c");
    assert_eq!(held.strong_count(), 1);
    assert!(!format!("{:?}", owner.sessions.auth()).contains("a@b.c"));
    tell(&mut owner, update, "authenticated", "d@b.c");
    assert_eq!(known(&owner).unwrap(), ["d@b.c"]);
    assert_eq!(held.strong_count(), 0);
    for state in ["unauthenticated", "not_required", "unknown"] {
        tell(&mut owner, update, "authenticated", "a@b.c");
        tell(&mut owner, update, state, "a@b.c");
        assert_eq!(known(&owner), None, "{state}");
    }
    // The way of before is not read, nor printed.
    tell(&mut owner, "_auth/status_update", "authenticated", "a@b.c");
    assert_eq!(known(&owner), None);

    tell(&mut owner, update, "authenticated", "a@b.c");
    owner.sessions.take_changes();
    owner.sessions.agent().end();
    // Fails if it is known for longer.
    owner.until(|it| it.auth().accounts().is_none());
    assert!(owner.sessions.take_changes().contains(&Change::Auth));
}

#[test]
fn who_the_user_is_is_not_taken_from_an_agent_that_was_told_to_end() {
    let mut owner = start(&account("who-late"), &["--auth-status"]);
    let accounts = json!([{"label": "Pro", "email": "a@b.c"}]);
    let params = json!({"state": "authenticated", "accounts": accounts});
    let late = json!({"method": "auth/status_update", "params": params});
    owner.sessions.agent().request("_tell", late, |_| {});
    owner.sessions.forget_who();
    owner.sessions.agent().close();
    let mut is_over = false;
    while !is_over {
        let news = owner.news.recv_timeout(WAIT).expect("it ends");
        let event = owner.sessions.receive(news);
        assert!(owner.sessions.auth().accounts().is_none());
        is_over = matches!(event, Some(xm_agents::AgentEvent::Exited(_)));
    }
    // It did say it.
    assert_eq!(owner.sessions.auth().said(), SignedIn::Yes);
}

#[test]
fn an_agent_is_not_sent_what_it_does_not_say_that_it_knows() {
    let mut owner = start(&account("less"), &["--no-logout"]);
    let before = owner.last_request();
    owner.sessions.ask_auth_status();
    assert!(!owner.sessions.sign_out());
    // Only what was sent to know the number.
    assert_eq!(owner.last_request(), before + 1);
    assert_eq!(owner.sessions.auth().work(), None);
}

/// What the agent says of the user, and whether also who that is.
fn known(owner: &Owner) -> (SignedIn, bool) {
    let auth = owner.sessions.auth();
    (auth.said(), auth.accounts().is_some())
}

/// An agent that holds back its first answer about the user, who `is_in`.
fn start_late(name: &str, is_in: bool) -> Owner {
    let account = account(&format!("late-{name}"));
    if is_in {
        std::fs::write(&account, "").unwrap();
    }
    start(&account, &["--auth-status", "--late-status", "--expired"])
}

/// Has the agent give the answer that it held back, after it told this.
fn tell_first(owner: &mut Owner, method: &str, state: &str) {
    let params = json!({"state": state, "accounts": [{"label": "Pro", "email": "a@b.c"}]});
    owner.ask("_tell", json!({"method": method, "params": params}));
}

#[test]
fn an_answer_from_before_the_user_signed_in_or_out_does_not_count_after_it() {
    for (is_in, is_asked_again) in [(false, false), (false, true), (true, false), (true, true)] {
        let mut owner = start_late(&format!("{is_in}-{is_asked_again}"), is_in);
        // As the chat does when the agent is ready, and again when that is done.
        owner.sessions.ask_auth_status();
        assert!(match is_in {
            true => owner.sessions.sign_out(),
            false => owner.sessions.sign_in("browser"),
        });
        owner.until(|it| it.auth().work().is_none());
        if is_asked_again {
            owner.sessions.ask_auth_status();
            owner.ask("_echo", Value::Null);
        } else {
            // The way of before, which is not read.
            tell_first(&mut owner, "_auth/status_update", "");
        }
        let said = if is_in { SignedIn::No } else { SignedIn::Yes };
        assert_eq!(known(&owner), (said, !is_in && is_asked_again));
    }
}

#[test]
fn an_answer_from_before_an_update_or_a_refusal_does_not_take_its_place() {
    for told in ["authenticated", "unauthenticated", "refused", "unknown"] {
        let is_in = told != "authenticated";
        let mut owner = start_late(told, is_in);
        owner.sessions.ask_auth_status();
        if told == "refused" {
            owner.create();
            tell_first(&mut owner, "_auth/status_update", "");
        } else {
            tell_first(&mut owner, "auth/status_update", told);
        }
        // That it is not known takes the place of nothing.
        let is_yes = !is_in || told == "unknown";
        let said = if is_yes { SignedIn::Yes } else { SignedIn::No };
        assert_eq!(known(&owner), (said, is_yes), "{told}");
    }
}

#[test]
fn a_refusal_from_before_the_question_does_not_take_the_place_of_its_answer() {
    let mut owner = start(&account("late-refusal"), &["--auth-status"]);
    owner.sessions.create(&std::env::temp_dir());
    let refusal = owner.news.recv_timeout(WAIT).expect("it is refused");
    owner.sign_in();
    owner.until(|it| it.auth().work().is_none());
    // As the chat does then. The refusal comes only after it.
    owner.sessions.ask_auth_status();
    owner.sessions.receive(refusal);
    assert_eq!(known(&owner), (SignedIn::No, false));
    owner.ask("_echo", Value::Null);
    assert_eq!(known(&owner), (SignedIn::Yes, true));
}
