//! Who pays, chosen for one chat where that is started; and chats of before, which keep who paid.

use std::cell::Cell;
use std::rc::Rc;

use serde_json::json;
use xm_project::{ApiKind, KeySent, ModelProvider};

use super::paid_by::{given, open_paid, work};
use super::past::{LINK, keeping};
use super::*;
use crate::agents_tab::providers::ProvidersChanged;
use crate::secrets::tests::Memory;

const LINE: &str = "agent-payer-acme-fake";
const OWN: &str = "agent-paid-by-0";
const WORK: &str = "agent-paid-by-1";
const OWN_HERE: Option<&str> = Some("Its own sign-in, for this chat");
const KEY: Option<&str> = Some("Key: Work");

/// A room whose agent has its own account, and the key `hush` of Work, which it never used.
fn open_own<'a>(
    name: &str,
    args: &[&str],
    cx: &'a mut TestAppContext,
) -> (Room<'a>, Memory, String) {
    let (mut room, memory, id) = open_paid(name, args, cx);
    room.choose_provider(None);
    change_options("fake", &mut room, |it| it.accepted_before.clear());
    room.see_providers();
    (room, memory, id)
}

impl Room<'_> {
    /// As the form does once it saved one.
    fn see_providers(&mut self) {
        self.cx.update(|_, cx| cx.set_global(ProvidersChanged));
        self.cx.run_until_parked();
    }

    fn payer_line(&mut self) -> Option<String> {
        self.cx.run_until_parked();
        let key = agent("fake", &[]).key;
        let agents = self.cx.update(|_, cx| Agents::global(cx));
        let said = self
            .panel
            .read_with(self.cx, |it, cx| it.payers.in_words(&key, agents.read(cx)));
        assert_eq!(said.is_some(), self.is_drawn_now(LINE));
        said
    }

    /// Chooses who pays for the next chat, and gives back what is asked then, if something is.
    fn pay_with(&mut self, row: &'static str) -> Option<String> {
        self.click(LINE);
        self.click(row);
        Some(self.asked_over()?.1)
    }

    fn starts(&mut self) {
        self.click("agent-acme-fake");
        self.until(ChatState::Ready);
    }
}

#[gpui::test]
fn a_key_is_chosen_for_one_chat_and_asked_about_once(cx: &mut TestAppContext) {
    let (mut room, memory, id) = open_own("one", &[], cx);
    assert_eq!(
        room.payer_line().as_deref(),
        Some("Paid by: Its own sign-in")
    );
    memory.take_asked();
    let asked = room.pay_with(WORK).unwrap();
    let begin = "Your next chat with The fake uses the key Work at https://a.example/v1. Whoever \
                 owns the key pays for each use.";
    assert!(asked.starts_with(begin), "{asked}");
    room.answer("ssh-no");
    // A second press asks nothing more, and without a yes all is as it was.
    let key = agent("fake", &[]).key;
    room.panel.update(room.cx, |it, cx| {
        it.choose_payer(key.clone(), Some(id.clone()), cx);
        it.choose_payer(key, Some(id.clone()), cx);
    });
    room.answer("ssh-no");
    assert_eq!(room.asked_over(), None);
    assert_eq!(
        room.payer_line().as_deref(),
        Some("Paid by: Its own sign-in")
    );
    assert!(room.kept_options().accepted_before.is_empty());

    // The rows are still there.
    room.click(WORK);
    room.answer("ssh-yes");
    assert!(!room.is_drawn_now(WORK));
    let line = "Paid by: Work, for the next chat";
    assert_eq!(room.payer_line().as_deref(), Some(line));
    assert!(memory.take_asked().is_empty());
    room.starts();
    assert_eq!(room.asked_of_providers(), given("hush"));
    assert_eq!(room.paid_by().as_deref(), KEY);
    // The page of the agent is as it was, and so is the next chat.
    assert_eq!(room.kept_options().provider, None);
    room.leave_anyway();
    assert_eq!(
        room.payer_line().as_deref(),
        Some("Paid by: Its own sign-in")
    );
    room.starts();
    assert_eq!(
        (room.asked_of_providers(), room.paid_by()),
        (json!([]), None)
    );

    // Not asked again for the same key, and for another it is.
    room.leave_anyway();
    assert_eq!(room.pay_with(WORK), None);
    assert_eq!(room.payer_line().as_deref(), Some(line));
    // Back, without a word.
    assert_eq!(room.pay_with(OWN), None);
    room.starts();
    assert_eq!(
        (room.asked_of_providers(), room.paid_by()),
        (json!([]), None)
    );
    room.leave_anyway();
    let other = work().with_new_key();
    room.providers().write(&id, &work(), &other).unwrap();
    room.keep_key(&id, "hush-2");
    room.see_providers();
    assert!(room.pay_with(WORK).is_some());
    room.answer("ssh-yes");
    room.starts();
    assert_eq!(room.asked_of_providers(), given("hush-2"));
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn its_own_sign_in_is_chosen_for_one_chat(cx: &mut TestAppContext) {
    let (mut room, memory, _) = open_paid("one-own", &[], cx);
    // Nothing to choose without a provider that is known.
    assert_eq!(room.payer_line(), None);
    room.see_providers();
    assert_eq!(room.payer_line().as_deref(), Some("Paid by: Work"));
    assert_eq!(room.pay_with(OWN), None);
    let line = "Paid by: Its own sign-in, for the next chat";
    assert_eq!(room.payer_line().as_deref(), Some(line));
    room.starts();
    assert_eq!(room.asked_of_providers(), json!([]));
    assert_eq!(room.paid_by().as_deref(), OWN_HERE);
    assert!(memory.take_asked().is_empty());

    // Started again with nothing said it is the same chat, and after that a new one.
    let close = |room: &mut Room| {
        room.chat(|it| it.sessions().unwrap().agent().close());
        room.until(ChatState::Over);
        room.click("agent-start-again");
        room.until(ChatState::Ready);
    };
    close(&mut room);
    assert_eq!(room.paid_by().as_deref(), OWN_HERE);
    room.say("say One.");
    close(&mut room);
    assert_eq!(room.paid_by().as_deref(), KEY);
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn a_yes_for_one_chat_is_none_for_all(cx: &mut TestAppContext) {
    let (mut room, _, id) = open_own("one-not-all", &[], cx);
    // As in a copy of an agent: chosen, and never asked about.
    change_options("fake", &mut room, |it| it.provider = Some(id.clone()));
    assert!(room.pay_with(WORK).is_some());
    room.answer("ssh-yes");
    room.starts();
    assert_eq!(room.paid_by().as_deref(), KEY);
    room.leave_anyway();
    room.click("agent-acme-fake");
    let why = room.is_not_started();
    assert!(why.contains("You did not say yet"), "{why}");
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn only_what_the_agent_takes_can_be_chosen(cx: &mut TestAppContext) {
    let (mut room, _, _) = open_own("one-kinds", &[], cx);
    let other = ModelProvider {
        name: "Other".into(),
        key: Some(KeySent::Bearer),
        ways: [(ApiKind::OpenaiResponses, "https://b.example".into())].into(),
        ..work()
    };
    room.providers().add(&other).unwrap();
    let none = ModelProvider {
        name: "None".into(),
        key: None,
        ..work()
    };
    room.providers().add(&none).unwrap();
    room.see_providers();
    room.click(LINE);
    // One without a key that is elsewhere is never there; what it takes is known once it has run.
    assert!(room.is_drawn_now("agent-paid-by-2") && !room.is_drawn_now("agent-paid-by-3"));
    room.click(LINE);
    room.starts();
    room.until_it_says_what_it_takes();
    room.leave_anyway();
    room.click(LINE);
    assert!(room.is_drawn_now(WORK) && !room.is_drawn_now("agent-paid-by-2"));
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn who_pays_is_chosen_with_the_keyboard(cx: &mut TestAppContext) {
    let (mut room, _, _) = open_own("one-keys", &[], cx);
    let half = Duration::from_millis(500);
    room.let_pass(half);
    assert_eq!(room.after("home"), "agent fake");
    assert_eq!(room.after("down"), "past fake");
    assert_eq!(room.after("right"), "payers fake");
    assert_eq!(room.after("enter"), "payers fake");
    assert_eq!(room.after("down"), "own fake");
    assert_eq!(room.after("down"), "key fake");
    // One that may be meant for what was there before does nothing.
    room.cx.simulate_keystrokes("enter");
    assert_eq!(room.asked_over(), None);
    room.let_pass(half);
    room.cx.simulate_keystrokes("enter");
    assert!(room.asked_over().is_some());
    room.answer("ssh-yes");
    // Enter starts the chat then, and not the one that was held.
    assert_eq!(room.choice(), "agent fake");
    room.let_pass(half);
    room.cx.simulate_keystrokes("enter");
    room.until(ChatState::Ready);
    assert_eq!(room.paid_by().as_deref(), KEY);
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn what_the_page_has_makes_no_difference_to_it_and_a_yes_that_is_gone_does(
    cx: &mut TestAppContext,
) {
    let (mut room, memory, _) = open_paid("one-meanwhile", &[], cx);
    room.choose_provider(None);
    room.see_providers();
    for is_gone in [false, true] {
        assert_eq!(room.pay_with(WORK), None);
        let silent = memory.ignore("/key");
        memory.take_asked();
        room.click("agent-acme-fake");
        room.until_keychain(&memory, "/key");
        change_options("fake", &mut room, |it| match is_gone {
            true => it.accepted_before.clear(),
            false => it.tools = [("a-set".into(), false)].into(),
        });
        drop(silent);
        if is_gone {
            let why = room.is_not_started();
            assert!(
                why.ends_with("It was changed or removed meanwhile."),
                "{why}"
            );
        } else {
            room.until(ChatState::Ready);
            assert_eq!(room.paid_by().as_deref(), KEY);
        }
        room.leave_anyway();
    }
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn the_list_of_those_of_before_is_opened_with_it_too(cx: &mut TestAppContext) {
    let kept = keeping("paid-one-list", &[("a", json!("One"), "say Before.")]);
    let (mut room, _, _) = open_paid("one-list", &[&kept], cx);
    room.choose_provider(None);
    room.see_providers();
    assert_eq!(room.pay_with(WORK), None);
    room.click(LINK);
    room.until_past(1);
    assert_eq!(room.paid_by().as_deref(), KEY);
    assert!(room.asked_for_first().is_some());
    room.answer("ssh-no");
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn a_chat_that_is_not_begun_leaves_the_choice_for_the_next(cx: &mut TestAppContext) {
    let kept = keeping("paid-one-no", &[("a", json!("One"), "say Before.")]);
    let (mut room, _, id) = open_paid("one-no", &[&kept], cx);
    room.see_providers();
    room.list();
    let past = room.chat(|it| it.past_rows()[0].past.clone()).unwrap();
    room.leave_anyway();
    let work = room.work();
    let no_trust = |room: &mut Room| {
        let work = work.clone();
        room.cx
            .update(|_, cx| crate::agent_trust::stop_trusting(work, cx));
        room.cx.run_until_parked();
    };
    no_trust(&mut room);
    assert_eq!(room.pay_with(OWN), None);
    let line = Some("Paid by: Its own sign-in, for the next chat");
    for _ in 0..2 {
        room.click("agent-acme-fake");
        assert_eq!(room.state(), Some(ChatState::Asking));
        room.answer("ssh-no");
        assert_eq!(room.state(), None);
        // Or the next click would have the key pay.
        assert_eq!(room.payer_line().as_deref(), line);
    }
    room.click("agent-acme-fake");
    room.answer("ssh-yes");
    room.until(ChatState::Ready);
    assert_eq!(room.paid_by().as_deref(), OWN_HERE);
    room.leave_anyway();
    assert_eq!(room.payer_line().as_deref(), Some("Paid by: Work"));

    // What paid a chat of before is not for a new one.
    no_trust(&mut room);
    let key = agent("fake", &[]).key;
    room.panel.update_in(room.cx, |it, window, cx| {
        it.begin(window, cx, |it, cx| {
            it.start_paid_by(key, Aim::Open(past), Some(&id), cx);
        });
    });
    room.answer("ssh-no");
    assert_eq!(room.payer_line().as_deref(), Some("Paid by: Work"));
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn a_double_click_on_who_pays_starts_nothing(cx: &mut TestAppContext) {
    let (mut room, _, _) = open_own("one-double", &[], cx);
    room.click(LINE);
    let at = room.cx.debug_bounds(OWN).unwrap().center();
    room.cx.simulate_click(at, Modifiers::default());
    assert!(!room.is_drawn_now(OWN));
    // What is there now, as the list is shorter.
    let at = room.cx.debug_bounds("agent-acme-fake").unwrap().center();
    let (button, modifiers) = (gpui::MouseButton::Left, Modifiers::default());
    room.cx.simulate_event(gpui::MouseDownEvent {
        button,
        position: at,
        modifiers,
        click_count: 2,
        first_mouse: false,
    });
    room.cx.simulate_event(gpui::MouseUpEvent {
        button,
        position: at,
        modifiers,
        click_count: 2,
    });
    assert_eq!(room.state(), None);
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn all_of_the_line_is_there_in_a_narrow_panel(cx: &mut TestAppContext) {
    let (mut room, _, _) = open_paid("one-narrow", &[], cx);
    room.see_providers();
    room.pay_with(OWN);
    let wide = room.cx.debug_bounds(LINE).unwrap();
    room.workspace.update(room.cx, |it, cx| {
        it.secondary_dock.resize(px(220.0));
        cx.notify();
    });
    assert!(room.is_drawn_now(LINE));
    let narrow = room.cx.debug_bounds(LINE).unwrap();
    let card = room.cx.debug_bounds("agent-acme-fake").unwrap();
    // It goes on in another line, inside of what is around it.
    assert!(narrow.size.height > wide.size.height);
    assert!(narrow.right() <= card.right() && narrow.bottom() <= card.bottom());
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn who_can_pay_is_heard_only_from_the_last_that_reads_it(cx: &mut TestAppContext) {
    let (room, _, _) = open_own("one-last", &[], cx);
    let heard = Rc::new(Cell::new(0));
    let counted = heard.clone();
    let _counting = room
        .cx
        .update(|_, cx| cx.observe(&room.panel, move |_, _| counted.set(counted.get() + 1)));
    // An older one could end after it, with what was there before.
    for _ in 0..3 {
        room.panel.update(room.cx, |it, cx| it.read_payers(cx));
    }
    room.cx.run_until_parked();
    assert_eq!(heard.get(), 1);
    remove_machine(&room.folder.0);
}
