//! Chats of before that are opened with another account than they had (`agent_chat/paid_before.rs`).

use serde_json::json;
use xm_project::{ApiKind, ModelProvider, PaidChats, Payer};

use super::paid_by::{ADDRESS, open_paid, work};
use super::past::{LINK, keeping};
use super::*;

impl Room<'_> {
    fn paid_chats(&self) -> PaidChats {
        PaidChats::new(&self.sessions.0)
    }

    /// Leaves what there is, and has the agent list the chats that it keeps.
    fn list(&mut self) {
        if self.state().is_some() {
            self.leave_anyway();
            self.until_left();
        }
        self.click(LINK);
        self.until_past(1);
    }

    /// What is asked when the first of them is chosen, if something is.
    fn asked_for_first(&mut self) -> Option<String> {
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

    fn opens_first(&mut self) {
        assert_eq!(self.asked_for_first(), None);
        self.until(ChatState::Ready);
        assert!(self.copy_all().contains("Before."));
    }
}

fn payer(provider: &str, address: &str) -> Payer {
    Payer {
        provider: provider.into(),
        address: address.into(),
    }
}

#[gpui::test]
fn one_is_opened_with_another_account_only_if_the_user_says_so(cx: &mut TestAppContext) {
    let kept = keeping("paid-before", &[("a", json!("One"), "say Before.")]);
    let (mut room, _, id) = open_paid("before", &[&kept], cx);
    room.list();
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
    room.list();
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
