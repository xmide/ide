//! The chats of before that an agent keeps, listed in the panel and opened again.

use serde_json::{Value, json};

use super::super::past::{notes, nothing_in_words, when};
use super::*;
use crate::agent_chat::Aim;
use crate::agents::tests::key;

pub(super) const LINK: &str = "agent-past-acme-fake";
const LATE: Duration = Duration::from_secs(10);

mod again;
mod changed;
mod here;
mod in_terminal;
mod more;

fn work_of(name: &str) -> PathBuf {
    let folder = format!("xmide-agents-{name}-{}/work", std::process::id());
    std::env::temp_dir().canonicalize().unwrap().join(folder)
}

/// What tells the fake agent of `name` to keep these, each an id, a title and what it does when it
/// is opened.
pub(super) fn keeping(name: &str, all: &[(&str, Value, &str)]) -> String {
    let one = |(id, title, script): &(&str, Value, &str)| {
        json!({"sessionId": id, "title": title, "cwd": work_of(name), "script": script,
            "updatedAt": "2020-01-02T03:04:05Z"})
    };
    format!(
        "--kept={}",
        Value::from_iter(all.iter().map(one).collect::<Vec<_>>())
    )
}

/// The panel, with the agent asked for these in a folder that is trusted.
fn open_list<'a>(
    name: &str,
    all: &[(&str, Value, &str)],
    args: &[&str],
    cx: &'a mut TestAppContext,
) -> Room<'a> {
    let kept = keeping(name, all);
    let mut room = open(name, &[&[&*kept], args].concat(), cx);
    room.trust();
    room.click(LINK);
    room
}

fn user(text: &str) -> String {
    let said = json!({"sessionUpdate": "user_message_chunk", "content": {"type": "text",
        "text": text}});
    format!("update {said}\n")
}

impl Room<'_> {
    pub(super) fn until_past(&mut self, count: usize) {
        self.until_chat("the list", |it| {
            it.past_rows().len() == count
                && !it.is_looking_again()
                && it
                    .past()
                    .is_some_and(|it| !it.is_asking() && it.folder().is_some())
        });
        self.cx.run_until_parked();
    }

    /// Until the agent of the chat that was left has ended: it may write in it until then, so the
    /// same one is not opened again before.
    pub(super) fn until_left(&mut self) {
        let chat = self.panel.read_with(self.cx, |it, _| it.chat.clone());
        wait_until(&self.workspace, "its end", self.cx, &|cx| {
            chat.read_with(cx, |it, _| !it.has_leaving())
        });
    }

    /// Another window with the same folder.
    pub(super) fn other_window(&mut self) -> gpui::WeakEntity<Workspace> {
        let folder = self.folder.0.join("work");
        let (other, cx) = self.cx.add_window_view(Workspace::new);
        other.update_in(cx, |it, window, cx| {
            it.open_folder(folder, window, cx).unwrap();
        });
        other.downgrade()
    }

    fn until_failed(&mut self) {
        self.until_chat("the no", |it| it.past_problem().is_some());
    }

    /// The names in the list, as they are drawn.
    fn past_names(&mut self) -> Vec<String> {
        let name = |it: &crate::agent_chat::PastRow| {
            let nth = it.name.nth.map(|it| format!(" #{it}")).unwrap_or_default();
            let words = if it.name.is_its { "" } else { "~" };
            format!("{words}{}{nth}", it.name.text)
        };
        self.chat(|it| it.past_rows().iter().map(name).collect())
            .unwrap()
    }

    fn nothing(&mut self) -> String {
        self.chat(nothing_in_words).unwrap()
    }

    fn is_listing(&mut self) -> bool {
        self.chat(Chat::is_listing).unwrap()
    }

    fn has_list_the_keyboard(&mut self) -> bool {
        self.cx.run_until_parked();
        self.panel
            .update_in(self.cx, |it, window, _| it.past.focus.is_focused(window))
    }

    fn press_enter(&mut self, is_held: bool) {
        self.cx.simulate_event(gpui::KeyDownEvent {
            keystroke: gpui::Keystroke::parse("enter").unwrap(),
            is_held,
        });
        self.cx.run_until_parked();
    }
}

#[gpui::test]
fn past_chats_are_listed_by_their_agent_once_the_folder_is_trusted(cx: &mut TestAppContext) {
    let all = [
        (
            "a",
            json!("\u{1f469}\u{200d}\u{1f4bb} Fix the\nlogin\u{202e}"),
            "",
        ),
        ("b", json!("\u{2705} Same"), ""),
        ("c", json!(null), ""),
        ("d", json!("d"), ""),
        ("e", json!(" \u{2705}\u{fe0f} Same "), ""),
        ("f", json!("\u{200b} \n"), ""),
        ("g", json!("x".repeat(200)), ""),
    ];
    let kept = keeping("past-list", &all);
    let mut room = open("past-list", &[&kept], cx);
    room.click(LINK);
    // Nothing is started before the answer, and the list has the keyboard after it.
    assert_eq!(room.state(), Some(ChatState::Asking));
    assert!(room.is_listing() && room.nothing().contains("asked whether agents may"));
    room.cx.executor().advance_clock(Duration::from_millis(500));
    room.click("ssh-yes");
    room.until_past(7);
    assert!(room.has_list_the_keyboard());
    // Never what the agent calls it.
    let expected = [
        "\u{1f469}\u{200d}\u{1f4bb} Fix the login\u{fffd}",
        // The two look the same.
        "\u{2705} Same #1",
        "~Without a name #1",
        "~Without a name #2",
        "\u{2705}\u{fe0f} Same #2",
        "\u{fffd}",
    ];
    let listed = room.past_names();
    assert_eq!(listed[..6], expected);
    assert!(listed[6].chars().count() <= 81 && listed[6].contains('\u{2026}'));
    // Nothing is sent from a list, nor stopped.
    for name in ["agent-prompt", "agent-stop", "agent-past-more"] {
        assert!(!room.is_drawn(name), "{name}");
    }
    assert_eq!(room.problem(), "");
    room.cx.executor().advance_clock(LATE);
    assert_eq!(room.problem(), "", "nothing is waited for");
}

#[gpui::test]
fn one_is_opened_with_its_conversation_and_the_draft_is_kept(cx: &mut TestAppContext) {
    let old = user("What is it?") + "say It is a test.\n" + &"say \\\n\nmore\n".repeat(200);
    let all = [("a", json!("One"), ""), ("b", json!("Two"), &*old)];
    let kept = keeping("past-open", &all);
    let mut room = open("past-open", &[&kept], cx);
    room.trust();
    room.click("agent-acme-fake");
    room.until(ChatState::Ready);
    room.cx.simulate_input("a draft");
    room.click("agent-leave");
    room.click(LINK);
    // The list takes the keyboard, also if the box had it.
    assert!(room.has_list_the_keyboard());
    room.until_past(2);
    room.cx.simulate_keystrokes("down down up down");
    room.press_enter(true);
    assert!(room.is_listing(), "it was held since before");
    room.press_enter(false);
    assert!(!room.is_listing());
    room.until(ChatState::Ready);
    // Held on, it sends nothing.
    room.cx.simulate_keystrokes("enter");
    room.cx.run_until_parked();
    assert_eq!(
        (room.written(), room.state()),
        ("a draft".into(), Some(ChatState::Ready))
    );
    assert!(room.copy_all().starts_with("What is it?\n\nIt is a test."));
    // It is at its end, and nothing in it needs the user.
    let bottom = room.panel.read_with(room.cx, |it, _| {
        let list = it.messages.list();
        list.logical_scroll_top().item_ix >= list.item_count()
    });
    assert!(bottom);
    assert_eq!(room.chat(Chat::waiting), Some(0));
    room.cx.executor().advance_clock(Duration::from_secs(1));
    // It goes on there.
    room.run("");
}

/// Whether this is said in place of the list, and nothing more is waited for.
fn is_said_instead(name: &str, args: &[&str], said: &str, cx: &mut TestAppContext) {
    let mut room = open_list(name, &[], args, cx);
    // Not only that it is not asked: it is not yet when it is ready.
    room.until_chat(said, |it| nothing_in_words(it).starts_with(said));
    room.cx.executor().advance_clock(LATE);
    room.cx.run_until_parked();
    assert_eq!(room.problem(), "");
}

/// The agent runs, so its list can be used until it ends (`tests/listed.rs`).
#[gpui::test]
fn one_is_opened_from_the_list_of_an_agent_that_is_gone(cx: &mut TestAppContext) {
    let all = [("a", json!("One"), "say of before")];
    let mut room = open_list("past-list-gone", &all, &[], cx);
    room.until_past(1);
    room.agent_goes();
    room.lasts(Duration::from_secs(2));
    assert!(room.is_listing() && room.gone().is_some());
    room.click("agent-past-0");
    room.until(ChatState::Ready);
    assert!(room.copy_all().contains("of before"));
    room.send("exit");
    room.until(ChatState::Over);
    // Past Chats does nothing until it is back.
    room.click("agent-start-again");
    assert!(room.copy_all().contains("of before"));
    room.agent_comes("The fake");
    room.click("agent-start-again");
    assert!(room.is_listing() && room.gone().is_none());
}

#[gpui::test]
fn an_agent_with_no_past_chats_says_so(cx: &mut TestAppContext) {
    is_said_instead("past-none", &[], "The fake has no past chats in ", cx);
}

#[gpui::test]
fn an_agent_that_cannot_list_them_says_so(cx: &mut TestAppContext) {
    let said = "The fake cannot list its past chats.";
    is_said_instead("past-cannot", &["--no-list"], said, cx);
}

#[gpui::test]
fn an_agent_that_does_not_answer_can_be_left(cx: &mut TestAppContext) {
    let file = std::env::temp_dir().join(format!("xm-past-never-{}", std::process::id()));
    let wait = format!("--wait={}", file.display());
    let mut room = open_list("past-never", &[], &["--list=never", &wait], cx);
    assert!(room.nothing().contains("is being started"));
    let in_tree = |room: &mut Room| room.chat(|it| it.own_state().0).unwrap();
    assert_eq!(in_tree(&mut room), "Starting");
    std::fs::write(&file, "").unwrap();
    room.until_chat("it is asked", |it| {
        it.past().is_some_and(|it| it.is_asking())
    });
    std::fs::remove_file(&file).unwrap();
    assert_eq!(room.nothing(), "Asking The fake for them\u{2026}");
    assert_eq!(in_tree(&mut room), "Idle");
    room.cx.executor().advance_clock(LATE);
    room.cx.run_until_parked();
    assert!(room.problem().contains("has not answered in 10 seconds"));
    assert!(room.is_drawn("agent-problem") && room.is_drawn("agent-past"));
    let process = room.process();
    room.click("agent-leave");
    room.until_gone(process);
}

#[gpui::test]
fn a_list_that_is_not_understood_does_not_seem_to_be_empty(cx: &mut TestAppContext) {
    let mut room = open_list("past-wrong", &[], &["--list=wrong"], cx);
    room.until_failed();
    assert_eq!(room.nothing(), "");
    assert!(room.is_drawn("agent-past-problem"));
}

#[gpui::test]
fn a_list_that_did_not_come_is_asked_for_again(cx: &mut TestAppContext) {
    let account = std::env::temp_dir().join(format!("xm-account-again-{}", std::process::id()));
    let its = format!("--account={}", account.display());
    let all = [("a", json!("One"), "")];
    let mut room = open_list("past-again", &all, &[&its, "--past-signed-in"], cx);
    room.until_failed();
    std::fs::write(&account, "").unwrap();
    room.click("agent-past-more");
    room.until_past(1);
    assert!(room.chat(Chat::past_problem).flatten().is_none());
    std::fs::remove_file(&account).unwrap();
}

#[gpui::test]
fn who_signs_in_gets_the_list_and_the_chat_that_were_refused(cx: &mut TestAppContext) {
    let account = std::env::temp_dir().join(format!("xm-account-past-{}", std::process::id()));
    let _ = std::fs::remove_file(&account);
    let its = format!("--account={}", account.display());
    let all = [("a", json!("One"), "say it is there")];
    let mut room = open_list("past-account", &all, &[&its, "--past-signed-in"], cx);
    room.until_failed();
    let problem = room.chat(Chat::past_problem).flatten().unwrap();
    let expected = "The fake did not list its past chats. Sign in to it first.";
    assert_eq!(problem.text, expected);
    room.choose("agent-way-0");
    room.until_past(1);
    std::fs::remove_file(&account).unwrap();
    room.click("agent-past-0");
    room.until(ChatState::Over);
    let expected = "The fake did not open this chat. Sign in to it first.";
    assert_eq!(room.problem(), expected);
    room.choose("agent-way-0");
    room.until(ChatState::Ready);
    assert_eq!(room.copy_all(), "it is there");
    std::fs::remove_file(&account).unwrap();
}

#[gpui::test]
fn more_are_shown_when_they_are_asked_for(cx: &mut TestAppContext) {
    let all = ["a", "b", "c"].map(|it| (it, json!("Same"), ""));
    let mut room = open_list("past-more", &all, &["--page=1"], cx);
    room.until_past(1);
    assert_eq!(room.past_names(), ["Same"]);
    room.click("agent-past-more");
    room.until_past(2);
    room.click("agent-past-more");
    room.until_past(3);
    assert_eq!(room.past_names(), ["Same #1", "Same #2", "Same #3"]);
    let has_more = room.chat(|it| it.past().unwrap().has_more());
    assert_eq!(has_more, Some(false));
}

#[gpui::test]
fn two_clicks_for_more_do_not_start_the_list_again(cx: &mut TestAppContext) {
    let all = ["a", "b", "c", "d"].map(|it| (it, json!(it.repeat(2)), ""));
    let mut room = open_list("past-twice", &all, &["--page=2"], cx);
    room.until_past(2);
    let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
    // Both before the folder was looked at, and once more when there are no others.
    chat.update(room.cx, |it, cx| {
        it.list_more(cx);
        it.list_more(cx);
    });
    room.cx.run_until_parked();
    assert!(room.past_names().len() >= 2);
    room.until_past(4);
    chat.update(room.cx, AgentChat::list_more);
    room.cx.run_until_parked();
    let is_asking = room.chat(|it| it.past().unwrap().is_asking());
    assert_eq!((room.past_names().len(), is_asking), (4, Some(false)));
}

#[gpui::test]
fn what_the_list_leaves_out_and_cannot_do_is_said(cx: &mut TestAppContext) {
    let mut kept = json!([{"sessionId": "a", "title": "One", "cwd": work_of("past-notes")}]);
    for id in ["b", "c"] {
        let other = json!({"sessionId": id, "cwd": "/other"});
        kept.as_array_mut().unwrap().push(other);
    }
    let kept = format!("--kept={kept}");
    let args = [&*kept, "--list=everywhere", "--no-past"];
    let mut room = open("past-notes", &args, cx);
    room.trust();
    room.click(LINK);
    room.until_past(1);
    let expected = [
        "The fake lists its chats, and cannot open them again.",
        "2 are of other folders, and are not shown.",
    ];
    assert_eq!(room.chat(notes).unwrap(), expected);
    room.click("agent-past-0");
    assert!(room.is_listing());
}

#[gpui::test]
fn one_that_is_never_there_can_be_left_and_is_no_work(cx: &mut TestAppContext) {
    let all = [("a", json!("One"), "say old\nhold")];
    let mut room = open_list("past-loading", &all, &[], cx);
    room.until_past(1);
    room.cx.executor().advance_clock(LATE);
    room.cx.run_until_parked();
    room.click("agent-past-0");
    room.until_chat("what it says", |it| {
        let entries = it.session().map(|it| it.conversation().entries().len());
        entries == Some(1)
    });
    assert_eq!(room.state(), Some(ChatState::Starting));
    assert!(!room.is_drawn("agent-stop"));
    // As long as that takes, and not since the agent was started.
    assert_eq!(room.problem(), "");
    room.cx.simulate_input("x");
    room.cx.simulate_keystrokes("enter");
    room.cx.run_until_parked();
    assert_eq!(room.written(), "x");
    room.cx.executor().advance_clock(LATE);
    room.cx.run_until_parked();
    let problem = room.problem();
    assert!(problem.contains("still opening this chat"), "{problem}");
    let process = room.process();
    room.click("agent-leave");
    room.until_gone(process);
    assert_eq!(room.written(), "x");
}

#[gpui::test]
fn a_click_counts_once_and_only_while_there_is_a_list(cx: &mut TestAppContext) {
    let all = ["a", "b", "c"].map(|it| (it, json!(it.repeat(3)), "say old"));
    let mut room = open_list("past-clicks", &all, &["--page=2"], cx);
    room.until_past(2);
    // The rest of a double click was for what was there before.
    let at = room.cx.debug_bounds("agent-past-1").unwrap().center();
    room.cx.simulate_event(gpui::MouseDownEvent {
        position: at,
        click_count: 2,
        ..Default::default()
    });
    room.cx.simulate_event(gpui::MouseUpEvent {
        position: at,
        click_count: 2,
        ..Default::default()
    });
    room.cx.run_until_parked();
    assert!(room.is_listing());
    room.click("agent-past-1");
    room.until(ChatState::Ready);
    // One that comes late is for nothing.
    let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
    chat.update(room.cx, |it, cx| {
        it.open_past(0, cx);
        it.list_more(cx);
        assert!(it.chat().unwrap().past().is_some_and(|it| !it.is_asking()));
    });
    room.cx.run_until_parked();
    assert_eq!(room.state(), Some(ChatState::Ready));
    assert_eq!(room.chat(|it| it.past_rows().len()), Some(2));
    room.click("agent-leave");
    room.click("agent-acme-fake");
    room.until(ChatState::Ready);
    chat.update(room.cx, AgentChat::list_more);
    assert_eq!(room.chat(Chat::is_of_before), Some(false));
    // The next list starts at its first.
    room.cx.simulate_keystrokes("x");
    room.click("agent-leave");
    room.click(LINK);
    room.until_past(2);
    let chosen = |room: &mut Room| room.panel.read_with(room.cx, |it, _| it.past.chosen);
    assert_eq!(chosen(&mut room), 0);
    for (keys, at) in [
        ("down", 1),
        ("down", 1),
        ("up up", 0),
        ("end", 1),
        ("home", 0),
    ] {
        room.cx.simulate_keystrokes(keys);
        assert_eq!(chosen(&mut room), at, "{keys}");
    }
}

#[gpui::test]
fn one_that_is_not_opened_says_why_and_leads_to_the_list(cx: &mut TestAppContext) {
    let all = [("a", json!("One"), "say old\nfail gone")];
    let mut room = open_list("past-fails", &all, &[], cx);
    room.until_past(1);
    room.click("agent-past-0");
    room.until(ChatState::Over);
    assert_eq!(room.problem(), "The fake did not open this chat.");
    assert!(room.said().starts_with("gone"));
    room.click("agent-start-again");
    assert!(room.is_listing() && room.has_list_the_keyboard());
    room.until_past(1);
}

#[gpui::test]
fn an_agent_that_ends_while_it_lists_says_so(cx: &mut TestAppContext) {
    let mut room = open_list("past-ends", &[], &["--slow-crash", "--list=never"], cx);
    room.until(ChatState::Over);
    assert!(!room.is_listing());
    room.click("agent-start-again");
    assert!(room.is_listing());
}

#[gpui::test]
fn the_folder_is_looked_at_again_before_one_is_opened(cx: &mut TestAppContext) {
    let all = [("a", json!("One"), "say old")];
    let mut room = open_list("past-trust", &all, &[], cx);
    room.until_past(1);
    let trusted = TrustedFolders::new(Some(&room.sessions.0));
    trusted.forget(&room.work()).unwrap();
    let process = room.process();
    room.click("agent-past-0");
    room.until(ChatState::Over);
    assert!(room.problem().contains("may not work in"));
    assert_eq!(room.chat(|it| it.session().is_some()), Some(false));
    room.until_gone(process);
}

#[gpui::test]
fn a_list_goes_with_the_trust_in_its_folder(cx: &mut TestAppContext) {
    let all = [("a", json!("One"), "")];
    let mut room = open_list("past-list-trust", &all, &[], cx);
    room.until_past(1);
    // Whoever gives the keyboard to the box, which is not there.
    let its = |it: &AgentsPanel, cx: &App| it.prompt.focus_handle(cx);
    let its = room.panel.read_with(room.cx, its);
    room.cx.update(|window, _| {
        window.focus(&its);
        window.refresh();
    });
    assert!(room.has_list_the_keyboard());
    let trusted = TrustedFolders::new(Some(&room.sessions.0));
    trusted.forget(&room.work()).unwrap();
    room.cx.update(|_, cx| {
        cx.default_global::<crate::agent_trust::AgentsAsked>();
    });
    room.until(ChatState::Over);
    assert!(!room.is_listing());
    assert!(room.problem().contains("may not work in"));
    // The box is there now, and has it.
    room.cx.run_until_parked();
    assert!(room.cx.update(|window, _| its.is_focused(window)));
}

#[gpui::test]
fn the_time_that_one_takes_is_not_that_of_the_list(cx: &mut TestAppContext) {
    let all = [("a", json!("One"), "say old\nhold")];
    let mut room = open_list("past-times", &all, &[], cx);
    room.until_past(1);
    let half = LATE / 2 + Duration::from_secs(1);
    room.cx.executor().advance_clock(half);
    room.click("agent-past-0");
    room.cx.executor().advance_clock(half);
    room.cx.run_until_parked();
    assert_eq!(room.problem(), "");
    room.cx.executor().advance_clock(half);
    room.cx.run_until_parked();
    assert!(room.problem().contains("still opening"));
}

#[gpui::test]
fn one_that_is_open_in_another_window_is_not_opened(cx: &mut TestAppContext) {
    let kept = keeping("past-other", &[("a", json!("One"), "say old")]);
    let path = std::env::var("PATH").unwrap();
    let mut room = open_with_agents("past-other", cx, |it, cx| {
        it.pretend(agent("fake", &[&kept]), found(), &path, cx);
        it.pretend(agent("other", &[&kept]), found(), &path, cx);
    });
    room.cx.executor().advance_clock(Duration::from_millis(500));
    room.trust();
    // As those of two other windows, of which one is with another agent.
    let mut elsewhere = Vec::new();
    for id in ["other", "fake"] {
        room.click(LINK);
        room.until_past(1);
        let its = room.other_window();
        let chat = room.cx.update(|_, cx| {
            let chat = cx.new(|cx| AgentChat::new(its, cx));
            chat.update(cx, |it, cx| it.start(key("acme", id), Aim::Past, cx));
            chat
        });
        let is = |chat: &Entity<AgentChat>, is_so: &dyn Fn(&Chat) -> bool, room: &mut Room| {
            wait_until(&room.workspace, "the other", room.cx, &|cx| {
                chat.read_with(cx, |it, _| it.chat().is_some_and(is_so))
            });
        };
        is(&chat, &|it| it.past_rows().len() == 1, &mut room);
        // Also before its agent is asked to.
        let is_open = room.cx.update(|_, cx| {
            chat.update(cx, |it, cx| it.open_past(0, cx));
            let panel_chat = room.panel.read(cx).chat.clone();
            let its = (panel_chat.entity_id(), panel_chat.read(cx).chat().unwrap());
            let past = &its.1.past_rows()[0].past;
            panel_chat.read(cx).in_use(its.0, past, cx).is_some()
        });
        assert_eq!(is_open, id == "fake");
        is(&chat, &|it| it.state() == ChatState::Ready, &mut room);
        let word = room.panel.read_with(room.cx, |it, cx| {
            let chat = it.chat.read(cx).chat().unwrap();
            let now = (jiff::Timestamp::now(), jiff::tz::TimeZone::UTC);
            it.past_state(&chat.past_rows()[0].past, &now, cx).word
        });
        assert_eq!(word, if id == "fake" { "Open" } else { "2 Jan 2020" });
        room.click("agent-past-0");
        assert_eq!(room.is_listing(), id == "fake", "{id}");
        room.click("agent-leave");
        // The next opens the same one there.
        room.until_left();
        elsewhere.push(chat);
    }
    // Until it is left there.
    room.click(LINK);
    room.until_past(1);
    for chat in elsewhere {
        chat.update(room.cx, AgentChat::leave);
        // Its agent may write in it until it has ended.
        wait_until(&room.workspace, "its end", room.cx, &|cx| {
            chat.read_with(cx, |it, _| !it.has_leaving())
        });
    }
    room.click("agent-past-0");
    room.until(ChatState::Ready);
}

#[gpui::test]
fn one_that_was_not_opened_in_another_window_can_be_here(cx: &mut TestAppContext) {
    let all = [("a", json!("One"), "fail gone")];
    let mut room = open_list("past-not-other", &all, &[], cx);
    room.until_past(1);
    let its = room.other_window();
    let other = room.cx.update(|_, cx| cx.new(|cx| AgentChat::new(its, cx)));
    let until = |room: &mut Room, is: &dyn Fn(&Chat) -> bool| {
        wait_until(&room.workspace, "the other", room.cx, &|cx| {
            other.read_with(cx, |it, _| it.chat().is_some_and(is))
        });
    };
    let fake = key("acme", "fake");
    other.update(room.cx, |it, cx| it.start(fake, Aim::Past, cx));
    until(&mut room, &|it| it.past_rows().len() == 1);
    other.update(room.cx, |it, cx| it.open_past(0, cx));
    until(&mut room, &|it| it.state() == ChatState::Over);
    room.click("agent-past-0");
    assert!(!room.is_listing());
}

#[gpui::test]
fn an_agent_that_can_only_go_on_says_that_the_rest_is_not_shown(cx: &mut TestAppContext) {
    let all = [("a", json!("One"), "hold"), ("b", json!("Two"), "")];
    let mut room = open_list("past-resume", &all, &["--resume"], cx);
    room.until_past(2);
    room.click("agent-past-0");
    room.until_chat("it is asked", |it| it.session().is_some());
    assert!(
        !room.is_drawn("agent-lacks-history"),
        "it may not be opened"
    );
    room.click("agent-leave");
    room.click(LINK);
    room.until_past(2);
    room.click("agent-past-1");
    room.until(ChatState::Ready);
    assert!(room.is_drawn("agent-lacks-history"));
    room.run("say on");
}

#[gpui::test]
fn a_chat_has_the_tools_that_were_on_when_it_began_or_was_opened_again(cx: &mut TestAppContext) {
    let all = [("a", json!("One"), "")];
    let mut room = open_list("past-tools", &all, &["--tools"], cx);
    let switch = |room: &mut Room, on| {
        change_options("fake", room, |it| {
            it.tools = [("xmide-editor".into(), on)].into();
        });
    };
    switch(&mut room, false);
    for is_on in [false, true] {
        room.until_past(1);
        room.click("agent-past-0");
        room.until(ChatState::Ready);
        // One that began without them does not get them now.
        switch(&mut room, true);
        room.say("use open_files");
        let said = room.copy_all();
        assert_eq!(said.contains("left_out"), is_on, "{said}");
        room.click("agent-leave");
        room.until_left();
        room.click(LINK);
    }
}

#[gpui::test]
fn in_one_that_is_full_nobody_goes_on(cx: &mut TestAppContext) {
    let all = [("a", json!("One"), "say old")];
    let mut room = open_list("past-full", &all, &[], cx);
    room.until_past(1);
    room.click("agent-past-0");
    room.until(ChatState::Ready);
    assert!(!room.is_drawn("agent-lacks-history"));
    let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
    chat.update(room.cx, |it, cx| it.pretend_full(cx));
    assert!(room.problem().contains("its end is missing"));
    room.send("say more");
    assert_eq!(
        (room.written(), room.copy_all()),
        ("say more".into(), "old".into())
    );
}

#[gpui::test]
fn subagents_of_before_are_not_said_to_be_at_work(cx: &mut TestAppContext) {
    let told = |id: &str| {
        let said = json!({"sessionUpdate": "subagent_update", "sessionId": id, "title": id,
            "state": {"state": "running"}});
        format!("in a {said}\n")
    };
    let all = [("a", json!("One"), &*told("Old"))];
    let mut room = open_list("past-children", &all, &[], cx);
    room.until_past(1);
    room.click("agent-past-0");
    room.until(ChatState::Ready);
    let state = |it: &Chat| {
        let states = it.subagents().iter().map(|it| it.state.0);
        (states.collect::<Vec<_>>(), it.may_subagents_go_on())
    };
    assert_eq!(room.chat(state).unwrap(), (vec!["Earlier"], false));
    assert!(!room.is_drawn("agent-stop"));
    // One of now is.
    room.run(told("New").trim_end());
    assert_eq!(
        room.chat(state).unwrap(),
        (vec!["Earlier", "Running"], true)
    );
}

#[test]
fn when_a_chat_was_used_is_said_as_the_user_counts_time() {
    let zone = jiff::tz::TimeZone::fixed(jiff::tz::offset(2));
    let now = "2026-12-27T10:00:00Z".parse().unwrap();
    let said = |at: &str| when(at.parse().ok(), now, &zone);
    let is = |at, word: &str, whole: &str| {
        assert_eq!(said(at), Some([word.into(), whole.into()]), "{at}");
    };
    is("2026-12-27T08:04:05Z", "10:04", "27 Dec 2026 10:04");
    // Before midnight there, and after it here.
    is("2026-12-26T22:30:00Z", "00:30", "27 Dec 2026 00:30");
    is("2026-12-26T21:59:00Z", "Yesterday", "26 Dec 2026 23:59");
    is("2026-12-21T12:00:00Z", "Monday", "21 Dec 2026 14:00");
    is("2026-12-20T12:00:00Z", "20 Dec", "20 Dec 2026 14:00");
    is("2025-12-28T12:00:00Z", "28 Dec 2025", "28 Dec 2025 14:00");
    // No time, one to come, and a clock that starts.
    for at in ["soon", "2026-12-28T12:00:00Z", "1970-01-01T00:00:00Z"] {
        assert_eq!(said(at), None, "{at}");
    }
}

/// Opens a chat that had a plan, and a subagent with another, with what was `said` after. How far
/// both are.
fn plans_after(name: &str, said: &str, cx: &mut TestAppContext) -> [Option<String>; 2] {
    let plan = super::plans::plan;
    let subagent = json!({"sessionUpdate": "subagent_update", "sessionId": "s", "title": "s",
        "state": {"state": "running"}});
    let of_s = plan("x.").replacen("update", "in s", 1);
    let script = format!(
        "{}{}update {subagent}\n{of_s}{said}",
        user("Do it"),
        plan("xx.")
    );
    let mut room = open_list(name, &[("a", json!("One"), &script)], &[], cx);
    room.until_past(1);
    room.click("agent-past-0");
    room.until(ChatState::Ready);
    let plans = |it: &Chat| [it.plan_of(None), it.plan_of(it.subagents().first())];
    let plans = room.chat(plans).unwrap();
    remove_machine(&room.folder.0);
    plans
}

#[gpui::test]
fn the_plans_of_one_that_is_opened_again_were_left_so(cx: &mut TestAppContext) {
    let [own, of_s] = plans_after("past-plan", "say Done.", cx);
    assert_eq!(own.as_deref(), Some("2 of 3 done, not finished"));
    assert_eq!(of_s.as_deref(), Some("1 of 2 done, not finished"));
}

#[gpui::test]
fn the_plan_of_a_turn_before_is_not_that_of_one_that_is_opened_again(cx: &mut TestAppContext) {
    let [own, _] = plans_after("past-no-plan", &(user("And this") + "say Done."), cx);
    assert_eq!(own, None);
}
