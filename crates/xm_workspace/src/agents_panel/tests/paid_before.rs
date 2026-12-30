//! Chats of before that are opened with another account than they had (`agent_chat/paid_before.rs`).

use serde_json::json;
use xm_project::{ApiKind, KeptAgentOptions, ModelProvider, PaidChats, Payer};

use super::paid_by::{ADDRESS, given, open_paid, work};
use super::past::{LINK, keeping};
use super::*;

impl Room<'_> {
    pub(super) fn paid_chats(&self) -> PaidChats {
        PaidChats::new(&self.sessions.0)
    }

    pub(super) fn kept_options(&self) -> AgentOptions {
        let kept = KeptAgentOptions::new(&self.sessions.0);
        kept.read("acme", "fake").unwrap()
    }

    fn leave_if_any(&mut self) {
        if self.state().is_some() {
            self.leave_anyway();
            self.until_left();
        }
    }

    /// Leaves what there is, and has the agent list the chats that it keeps.
    pub(super) fn list(&mut self) {
        self.leave_if_any();
        self.click(LINK);
        self.until_past(1);
    }

    /// The same after the user chose who pays for that chat.
    fn list_paid_by(&mut self, provider: Option<&str>) {
        self.leave_if_any();
        let key = agent("fake", &[]).key;
        let start = |it: &mut AgentsPanel, window: &mut Window, cx: &mut Context<AgentsPanel>| {
            it.begin(window, cx, |it, cx| {
                it.start_paid_by(key, Aim::Past, provider, cx)
            });
        };
        self.panel.update_in(self.cx, start);
        self.until_past(1);
    }

    /// What is asked when the first of them is chosen, if something is.
    pub(super) fn asked_for_first(&mut self) -> Option<String> {
        self.click("agent-past-0");
        let (folder, asked) = self.asked_over()?;
        assert_eq!(folder, "");
        // Nothing was opened, nor is by a second press.
        assert!(
            self.chat(|it| it.is_listing() && it.session().is_none())
                .unwrap()
        );
        Some(asked)
    }

    pub(super) fn opens_first(&mut self) {
        assert_eq!(self.asked_for_first(), None);
        self.until(ChatState::Ready);
        assert!(self.copy_all().contains("Before."));
    }
}

pub(super) fn payer(provider: &str, address: &str) -> Payer {
    Payer {
        provider: provider.into(),
        address: address.into(),
    }
}

#[gpui::test]
fn one_is_opened_with_another_account_only_if_the_user_says_so(cx: &mut TestAppContext) {
    let kept = keeping("paid-before", &[("a", json!("One"), "say Before.")]);
    let (mut room, _, id) = open_paid("before", &[&kept], cx);
    // Chosen for it, or it would be paid as before.
    room.list_paid_by(Some(&id));
    assert_eq!(room.paid_by().as_deref(), Some("Key: Work"));
    let asked = room.asked_for_first().unwrap();
    let was = "went to your own account with The fake.";
    let now = "to https://a.example/v1, paid by the key Work.";
    assert!(asked.contains(was) && asked.ends_with(now), "{asked}");
    room.answer("ssh-no");
    assert!(room.chat(Chat::is_listing).unwrap());
    assert_eq!(room.paid_chats().read("a"), Ok(None));

    assert!(room.asked_for_first().is_some());
    room.answer("ssh-yes");
    room.until(ChatState::Ready);
    assert!(room.copy_all().contains("Before."));
    let by_work = payer(&id, ADDRESS);
    assert_eq!(room.paid_chats().read("a"), Ok(Some(by_work.clone())));

    // With the same nothing is asked, and with the same at another address it is.
    room.list();
    room.opens_first();
    let moved = ModelProvider {
        ways: [(ApiKind::Anthropic, "https://b.example".into())].into(),
        ..work()
    };
    room.providers().write(&id, &work(), &moved).unwrap();
    room.keep_key(&id, "hush");
    room.choose_provider(Some(&id));
    room.list();
    let asked = room.asked_for_first().unwrap();
    assert!(
        asked.contains("went to https://a.example/v1, paid by the key Work."),
        "{asked}"
    );
    assert!(
        asked.contains("to https://b.example, paid by the key Work."),
        "{asked}"
    );
    room.answer("ssh-no");

    // Nor does it go to the account of the agent by itself.
    room.choose_provider(None);
    room.list();
    let asked = room.asked_for_first().unwrap();
    assert!(
        asked.ends_with("to your own account with The fake."),
        "{asked}"
    );
    room.answer("ssh-yes");
    room.until(ChatState::Ready);
    assert_eq!(room.paid_chats().read("a"), Ok(None));
    room.list();
    room.opens_first();
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn what_is_not_known_is_asked_and_what_cannot_be_written_is_not_opened(cx: &mut TestAppContext) {
    let kept = keeping("paid-unknown", &[("a", json!("One"), "say Before.")]);
    let (mut room, _, id) = open_paid("unknown", &[&kept], cx);
    let folder = room.sessions.0.join("paid-chats");
    room.paid_chats()
        .write("a", Some(&payer("gone", ADDRESS)))
        .unwrap();
    room.list_paid_by(Some(&id));
    let asked = room.asked_for_first().unwrap();
    assert!(
        asked.contains("paid by a key that is not there any more"),
        "{asked}"
    );
    room.answer("ssh-no");
    for file in std::fs::read_dir(&folder).unwrap() {
        std::fs::write(file.unwrap().path(), "chat = 1").unwrap();
    }
    let asked = room.asked_for_first().unwrap();
    assert!(
        asked.starts_with("Where what was said in it went is not known: "),
        "{asked}"
    );
    room.answer("ssh-no");

    // A file is where the folder is to be.
    std::fs::remove_dir_all(&folder).unwrap();
    std::fs::write(&folder, "").unwrap();
    assert!(room.asked_for_first().is_some());
    room.answer("ssh-yes");
    let told = room.told();
    assert!(
        told.starts_with("The chat was not opened, as it could not"),
        "{told}"
    );
    assert!(room.chat(Chat::is_listing).unwrap());
    std::fs::remove_file(&folder).unwrap();
    assert!(room.asked_for_first().is_some());
    room.answer("ssh-yes");
    room.until(ChatState::Ready);
    assert_eq!(room.paid_chats().read("a"), Ok(Some(payer(&id, ADDRESS))));
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn a_chat_that_is_paid_by_a_key_is_known_as_such_with_its_subagents(cx: &mut TestAppContext) {
    let (mut room, _, id) = open_paid("noted", &[], cx);
    room.click("agent-acme-fake");
    room.until(ChatState::Ready);
    room.cx.run_until_parked();
    let by_work = Ok(Some(payer(&id, ADDRESS)));
    assert_eq!(room.paid_chats().read("fake-1"), by_work);
    let child = json!({"sessionUpdate": "subagent_update", "sessionId": "b", "title": "One",
        "state": {"state": "running"}});
    room.run(&format!("in fake-1 {child}"));
    room.cx.run_until_parked();
    assert_eq!(room.paid_chats().read("b"), by_work);
    // Without a key nothing is written.
    room.choose_provider(None);
    std::fs::remove_dir_all(room.sessions.0.join("paid-chats")).unwrap();
    room.leave_anyway();
    room.click("agent-acme-fake");
    room.until(ChatState::Ready);
    room.say("say One.");
    assert!(!room.sessions.0.join("paid-chats").exists());

    // And if it cannot be written the user knows.
    std::fs::write(room.sessions.0.join("paid-chats"), "").unwrap();
    room.choose_provider(Some(&id));
    room.leave_anyway();
    room.click("agent-acme-fake");
    room.until(ChatState::Ready);
    let told = room.told();
    assert!(told.contains("is paid by a key: "), "{told}");
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn a_chat_of_before_is_opened_with_what_paid_it(cx: &mut TestAppContext) {
    let kept = keeping("paid-one-before", &[("a", json!("One"), "say Before.")]);
    let (mut room, memory, id) = open_paid("one-before", &[&kept], cx);
    room.paid_chats()
        .write("a", Some(&payer(&id, ADDRESS)))
        .unwrap();
    // Paid by a key, and the agent has its own sign-in since.
    room.choose_provider(None);
    room.list();
    assert_eq!((room.paid_by(), memory.take_asked().len()), (None, 0));
    room.opens_first();
    assert_eq!(room.paid_by().as_deref(), Some("Key: Work"));
    assert_eq!(room.asked_of_providers(), given("hush"));
    assert_eq!(room.paid_chats().read("a"), Ok(Some(payer(&id, ADDRESS))));

    // The other way round, and nothing is asked of the keychain for it but what the list needs.
    room.paid_chats().write("a", None).unwrap();
    room.choose_provider(Some(&id));
    room.list();
    room.opens_first();
    assert_eq!(
        room.paid_by().as_deref(),
        Some("Its own sign-in, for this chat")
    );
    assert_eq!(room.asked_of_providers(), json!([]));
    assert_eq!(room.paid_chats().read("a"), Ok(None));

    // With who was chosen where the list is opened, once they say so.
    room.choose_provider(None);
    room.list_paid_by(Some(&id));
    let asked = room.asked_for_first().unwrap();
    assert!(asked.contains("went to your own account"), "{asked}");
    room.answer("ssh-yes");
    room.until(ChatState::Ready);
    assert_eq!(room.paid_by().as_deref(), Some("Key: Work"));
    // And back to its own.
    room.list_paid_by(None);
    let asked = room.asked_for_first().unwrap();
    assert!(asked.contains("paid by the key Work"), "{asked}");
    room.answer("ssh-no");
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn a_key_that_is_another_or_has_no_yes_does_not_pay_again(cx: &mut TestAppContext) {
    let kept = keeping("paid-one-gone", &[("a", json!("One"), "say Before.")]);
    let (mut room, _, id) = open_paid("one-gone", &[&kept], cx);
    room.paid_chats()
        .write("a", Some(&payer(&id, ADDRESS)))
        .unwrap();
    room.choose_provider(None);
    let accepted = room.kept_options().accepted_before;
    assert_eq!(accepted.len(), 1);
    change_options("fake", &mut room, |it| it.accepted_before.clear());
    room.list();
    assert!(room.asked_for_first().is_some());
    room.answer("ssh-no");
    // Another key at the same address, and the yes of before.
    change_options("fake", &mut room, |it| it.accepted_before = accepted);
    let now = work().with_new_key();
    room.providers().write(&id, &work(), &now).unwrap();
    assert!(room.asked_for_first().is_some());
    room.answer("ssh-no");
    // A yes for another address than that chat went to.
    let moved = ModelProvider {
        ways: [(ApiKind::Anthropic, "https://b.example".into())].into(),
        ..now.clone()
    };
    room.providers().write(&id, &now, &moved).unwrap();
    let yes = room.accepted(&id).unwrap();
    change_options("fake", &mut room, |it| it.accept(id.clone(), yes));
    let asked = room.asked_for_first().unwrap();
    assert!(asked.contains("https://a.example/v1"), "{asked}");
    room.answer("ssh-no");
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn one_that_waits_for_its_key_is_open_for_the_others(cx: &mut TestAppContext) {
    let kept = keeping("paid-one-waits", &[("a", json!("One"), "say Before.")]);
    let (mut room, memory, id) = open_paid("one-waits", &[&kept], cx);
    room.paid_chats()
        .write("a", Some(&payer(&id, ADDRESS)))
        .unwrap();
    room.choose_provider(None);
    let its = room.other_window();
    let other = room.cx.update(|_, cx| cx.new(|cx| AgentChat::new(its, cx)));
    let key = agent("fake", &[]).key;
    other.update(room.cx, |it, cx| it.start(key, Aim::Past, cx));
    wait_until(&room.workspace, "the other list", room.cx, &|cx| {
        other.read_with(cx, |it, _| {
            it.chat().is_some_and(|it| it.past_rows().len() == 1)
        })
    });
    let _silent = memory.ignore("/key");
    room.list();
    room.click("agent-past-0");
    room.until_keychain(&memory, "/key");
    assert_eq!(room.chat(|it| it.process_id()), Some(None));

    // Two agents would write in it.
    let opens = |room: &mut Room| {
        other.update(room.cx, |it, cx| it.open_past(0, cx));
        other.read_with(room.cx, |it, _| !it.chat().unwrap().is_listing())
    };
    assert!(!opens(&mut room));
    let told = room.told();
    assert!(told.contains("open in another window"), "{told}");
    // Given up, it is free.
    room.let_pass(Duration::from_mins(2));
    room.is_not_started();
    assert!(opens(&mut room));
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn a_list_that_is_started_again_keeps_who_was_chosen_for_it(cx: &mut TestAppContext) {
    let kept = keeping("paid-one-again", &[("a", json!("One"), "say Before.")]);
    let (mut room, _, id) = open_paid("one-again", &[&kept], cx);
    room.paid_chats()
        .write("a", Some(&payer(&id, ADDRESS)))
        .unwrap();
    room.list_paid_by(None);
    room.chat(|it| it.sessions().unwrap().agent().close());
    room.until(ChatState::Over);
    room.click("agent-start-again");
    room.until_past(1);
    let asked = room.asked_for_first().unwrap();
    assert!(
        asked.ends_with("to your own account with The fake."),
        "{asked}"
    );
    room.answer("ssh-no");
    remove_machine(&room.folder.0);
}
