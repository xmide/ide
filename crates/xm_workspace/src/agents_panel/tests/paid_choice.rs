//! What the user can do when the agent does not get the key that it is to be paid by: try again, or
//! have the agent's own sign-in for that chat.

use serde_json::json;
use xm_agents::SignedIn;

use super::paid_by::{given, open_paid};
use super::*;
use crate::agent_chat::{KEY_SECRET, key_owner};
use crate::secrets::Secrets;

const AGAIN: &str = "agent-key-again";
const OWN: &str = "agent-key-own";

impl Room<'_> {
    fn has_choice(&mut self) -> bool {
        let has = self.is_drawn_now(AGAIN);
        assert_eq!(self.is_drawn_now(OWN), has);
        has
    }
}

#[gpui::test]
fn the_user_tries_again_or_takes_the_sign_in_of_the_agent_for_one_chat(cx: &mut TestAppContext) {
    let (mut room, memory, id) = open_paid("choice", &[], cx);
    let (owner, name) = (key_owner(&id), vec![KEY_SECRET.to_owned()]);
    let deleted = room.cx.update(|_, cx| Secrets::delete(&owner, name, cx));
    assert!(room.cx.executor().block_test(deleted).is_ok());
    room.click("agent-acme-fake");
    room.is_not_started();
    // Whole, however narrow the panel is.
    room.workspace.update(room.cx, |it, cx| {
        it.secondary_dock.resize(px(220.0));
        cx.notify();
    });
    room.cx.run_until_parked();
    let [again, own, prompt] =
        [AGAIN, OWN, "agent-prompt"].map(|it| room.cx.debug_bounds(it).unwrap());
    assert!(own.right() <= prompt.right() && again.right() <= prompt.right());
    // They are in the place of the one that is there for any chat that is over.
    assert!(room.has_choice() && !room.is_drawn_now("agent-start-again"));
    let first = room.number();
    // Not by the keyboard, however long a key is held.
    room.click("agent-prompt");
    for _ in 0..50 {
        room.cx.simulate_keystrokes("enter");
        room.cx.simulate_keystrokes("space");
        room.let_pass(Duration::from_millis(50));
    }
    assert_eq!(
        (room.number(), room.state()),
        (first, Some(ChatState::Over))
    );

    // Nor by a click that was meant for what was there before.
    room.click(AGAIN);
    room.is_not_started();
    let second = room.number();
    assert!(second > first);
    room.choose(AGAIN);
    assert!(room.number() > second);
    room.until(ChatState::Over);
    let third = room.number();
    room.click(OWN);
    assert_eq!(
        (room.number(), room.state()),
        (third, Some(ChatState::Over))
    );

    memory.take_asked();
    room.choose(OWN);
    room.until(ChatState::Ready);
    assert_eq!(room.asked_of_providers(), json!([]));
    assert_eq!(
        room.paid_by().as_deref(),
        Some("Its own sign-in, for this chat")
    );
    assert!(memory.take_asked().is_empty());
    // Read whole beside all the buttons, in a panel as narrow as before.
    let said = room.cx.debug_bounds("agent-paid-by").unwrap();
    assert!(said.size.width > px(150.0), "{said:?}");
    room.say("say One.");

    // Not for the next one, also with the button of a chat that ended.
    room.chat(|it| it.sessions().unwrap().agent().close());
    room.until(ChatState::Over);
    room.click("agent-start-again");
    room.is_not_started();
    room.keep_key(&id, "hush");
    room.choose(AGAIN);
    room.until(ChatState::Ready);
    assert_eq!(room.asked_of_providers(), given("hush"));
    assert_eq!(room.paid_by().as_deref(), Some("Key: Work"));
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn what_was_refused_is_written_again_and_not_sent(cx: &mut TestAppContext) {
    let account = std::env::temp_dir().join(format!("xm-account-paid-{}", std::process::id()));
    let _ = std::fs::remove_file(&account);
    let its = format!("--account={}", account.display());
    let (mut room, _, _) = open_paid("late", &[&its, "--late-refusal"], cx);
    room.click("agent-acme-fake");
    room.until(ChatState::Ready);
    assert!(!room.has_choice());
    room.send("say One.");
    room.until_chat("the no", |it| it.problem().is_some());
    room.cx.run_until_parked();
    assert!(room.has_choice() && room.is_drawn_now("agent-send"));
    room.choose(OWN);
    // Nothing is lost, and nothing is sent.
    room.until(ChatState::Ready);
    room.cx.run_until_parked();
    assert_eq!(room.written(), "say One.");
    let entries = |it: &Chat| it.session().unwrap().conversation().entries().len();
    assert_eq!(room.chat(entries), Some(0));

    // Of its own account it asks to sign in, and that is for this chat too.
    room.cx.simulate_keystrokes("enter");
    room.until_chat("the no", |it| it.problem().is_some());
    room.choose("agent-way-0");
    room.until_chat("the yes", |it| it.sign_ins == 1);
    assert_eq!(room.asked_of_providers(), json!([]));
    assert_eq!(
        room.paid_by().as_deref(),
        Some("Its own sign-in, for this chat")
    );
    std::fs::remove_file(&account).unwrap();
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn who_signs_in_for_one_chat_has_that_chat_again(cx: &mut TestAppContext) {
    let account = std::env::temp_dir().join(format!("xm-account-own-{}", std::process::id()));
    let _ = std::fs::remove_file(&account);
    let its = format!("--account={}", account.display());
    let (mut room, memory, _) = open_paid("login", &[&its], cx);
    install::with_terminals("/bin/cat".into(), &mut room);
    memory.refuse("/key", "reading password failed: -128");
    room.click("agent-acme-fake");
    room.is_not_started();
    room.choose(OWN);
    room.until(ChatState::Over);
    let refused = room.number();
    memory.take_asked();
    // Its agent is started again to know it.
    room.log_in("o k enter");
    room.until_chat("another chat", |it| it.number != refused);
    room.until(ChatState::Ready);
    assert_eq!(
        room.paid_by().as_deref(),
        Some("Its own sign-in, for this chat")
    );
    assert_eq!(room.asked_of_providers(), json!([]));
    assert!(memory.take_asked().is_empty());
    std::fs::remove_file(&account).unwrap();
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn signing_in_for_a_chat_that_was_left_does_not_touch_one_with_a_key(cx: &mut TestAppContext) {
    let account = std::env::temp_dir().join(format!("xm-account-left-{}", std::process::id()));
    let _ = std::fs::remove_file(&account);
    let its = format!("--account={}", account.display());
    let (mut room, memory, id) = open_paid("login-left", &[&its, "--late-refusal"], cx);
    install::with_terminals("/bin/cat".into(), &mut room);
    room.choose_provider(Some("gone"));
    room.click("agent-acme-fake");
    room.is_not_started();
    room.choose(OWN);
    room.until(ChatState::Ready);
    room.send("say One.");
    room.until_chat("the no", |it| it.problem().is_some());
    room.open_login();
    room.leave_anyway();
    room.choose_provider(Some(&id));
    room.click("agent-acme-fake");
    room.until(ChatState::Ready);
    let with_key = room.number();
    memory.take_asked();
    room.type_in_terminal("o k enter");
    let agents = room.cx.update(|_, cx| Agents::global(cx));
    let key = agent("fake", &[]).key;
    wait_until(&room.workspace, "the yes", room.cx, &|cx| {
        agents.read_with(cx, |it, _| it.signed_in(&key) == SignedIn::Yes)
    });
    room.cx.run_until_parked();
    assert_eq!(
        (room.number(), room.state()),
        (with_key, Some(ChatState::Ready))
    );
    assert!(memory.take_asked().is_empty());
    std::fs::remove_file(&account).unwrap();
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn a_session_that_is_refused_is_not_one_to_sign_in_for(cx: &mut TestAppContext) {
    let (mut room, _, _) = open_paid("signed-out", &["--signed-out"], cx);
    room.click("agent-acme-fake");
    room.is_stopped();
    room.choose(OWN);
    room.until(ChatState::Over);
    assert!(
        room.problem().ends_with("Sign in to it first."),
        "{}",
        room.problem()
    );
    assert!(room.is_drawn_now("agent-start-again") && !room.has_choice());
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn a_chat_that_ended_for_something_else_has_no_such_choice(cx: &mut TestAppContext) {
    let (mut room, memory, _) = open_paid("other-end", &[], cx);
    let silent = memory.ignore("/key");
    room.click("agent-acme-fake");
    room.until_keychain(&memory, "/key");
    let trusted = TrustedFolders::new(Some(&room.sessions.0));
    trusted.forget(&room.work()).unwrap();
    drop(silent);
    room.until(ChatState::Over);
    assert!(room.problem().starts_with("Agents may not work in "));
    assert!(!room.has_choice() && room.is_drawn_now("agent-start-again"));
    room.trust();
    room.leave_anyway();
    room.click("agent-acme-fake");
    room.until(ChatState::Ready);
    room.say("say One.");
    room.chat(|it| it.sessions().unwrap().agent().close());
    room.until(ChatState::Over);
    assert!(!room.has_choice() && room.is_drawn_now("agent-start-again"));
    remove_machine(&room.folder.0);
}
